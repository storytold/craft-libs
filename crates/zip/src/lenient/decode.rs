//! Bounded decoders for the bzip2, ZIP LZMA, XZ and Zstandard entry methods, from Craft
//! Anything's `decompress.rs`. Each caps its output at `max_out` bytes (`TooLarge` rather than
//! allocating without limit) and never panics on a corrupt or truncated stream.

use std::io;
#[cfg(any(feature = "lenient-bzip2", feature = "lenient-lzma"))]
use std::io::Read;
#[cfg(any(feature = "lenient-lzma", feature = "lenient-zstd"))]
use std::io::Write;

/// Why a decode stopped.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum DecompressError {
    #[error("the compressed stream is damaged")]
    Corrupt,
    #[error("the compressed stream ends early")]
    #[cfg(any(feature = "lenient-lzma", feature = "lenient-zstd"))]
    Truncated,
    #[error("the output would exceed the size limit")]
    TooLarge,
}

/// Why an xz decode stopped. Apart from [`DecompressError`], which is public and which only the
/// bzip2 decoder returns to apps.
#[cfg(feature = "lenient-lzma")]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum XzError {
    /// The stream is sound as far as it was read, but uses this check or filter, which the
    /// decoder lacks.
    Unsupported(&'static str),
    Decode(DecompressError),
}

#[cfg(feature = "lenient-lzma")]
impl From<DecompressError> for XzError {
    fn from(error: DecompressError) -> Self {
        XzError::Decode(error)
    }
}

/// A `Write` sink that collects at most `cap` bytes, then refuses the rest. The `exceeded` flag lets
/// the caller tell a size-limit stop from a genuine decode error.
#[cfg(any(feature = "lenient-lzma", feature = "lenient-zstd"))]
struct CapWrite {
    buf: Vec<u8>,
    cap: usize,
    exceeded: bool,
}

#[cfg(any(feature = "lenient-lzma", feature = "lenient-zstd"))]
impl CapWrite {
    fn new(cap: usize) -> Self {
        CapWrite { buf: Vec::new(), cap, exceeded: false }
    }
}

#[cfg(any(feature = "lenient-lzma", feature = "lenient-zstd"))]
impl Write for CapWrite {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        if self.buf.len().saturating_add(data.len()) > self.cap {
            self.exceeded = true;
            return Err(io::Error::other("output size limit reached"));
        }
        self.buf.extend_from_slice(data);
        Ok(data.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

fn cap_of(max_out: u64) -> usize {
    usize::try_from(max_out).unwrap_or(usize::MAX)
}

/// Read a `Read` source into a `Vec`, capped at `cap` bytes.
#[cfg(feature = "lenient-bzip2")]
fn read_capped(mut src: impl Read, cap: usize) -> Result<Vec<u8>, DecompressError> {
    let mut out = Vec::new();
    let mut chunk = [0u8; 64 * 1024];
    loop {
        match src.read(&mut chunk) {
            Ok(0) => return Ok(out),
            Ok(n) => {
                let slice = chunk.get(..n).unwrap_or(&[]);
                if out.len().saturating_add(slice.len()) > cap {
                    return Err(DecompressError::TooLarge);
                }
                out.extend_from_slice(slice);
            }
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(_) => return Err(DecompressError::Corrupt),
        }
    }
}

#[cfg(feature = "lenient-lzma")]
/// Decompress every xz stream, including standard stream padding, within one output budget.
pub(crate) fn xz(input: &[u8], max_out: u64) -> Result<Vec<u8>, XzError> {
    let ranges = xz_stream_ranges(input, max_out)?;
    let mut out = CapWrite::new(cap_of(max_out));
    for range in ranges.into_iter().rev() {
        let stream = input.get(range).ok_or(DecompressError::Truncated)?;
        let mut cursor = io::Cursor::new(stream);
        let before = out.buf.len();
        match lzma_rs::xz_decompress(&mut cursor, &mut out) {
            Ok(()) => {}
            Err(_) if out.exceeded => return Err(DecompressError::TooLarge.into()),
            Err(lzma_rs::error::Error::HeaderTooShort(_)) => return Err(DecompressError::Truncated.into()),
            Err(lzma_rs::error::Error::XzError(reason)) => {
                let stopped = XzStop { reason: &reason, read: cursor.position(), written: (out.buf.len() - before) as u64 };
                return Err(xz_unsupported(stream, &stopped).map_or(DecompressError::Corrupt.into(), XzError::Unsupported));
            }
            Err(_) => return Err(DecompressError::Corrupt.into()),
        }
    }
    Ok(out.buf)
}

#[cfg(feature = "lenient-lzma")]
/// Where lzma-rs gave up on a stream: why, how much of it was read, and how much data came out.
struct XzStop<'a> {
    reason: &'a str,
    read: u64,
    written: u64,
}

#[cfg(feature = "lenient-lzma")]
/// The check or filter `stream` declares that made lzma-rs stop, or `None` when the stream is
/// damaged. lzma-rs reports both as text in one error variant, so its reason counts only
/// when the stream header and the headers of the blocks up to the one it stopped at, each intact
/// by its own CRC-32, declare the same feature. `stream` is one that [`xz_stream_ranges`] found.
fn xz_unsupported(stream: &[u8], stopped: &XzStop<'_>) -> Option<&'static str> {
    if stream.get(..6)? != b"\xfd7zXZ\0" || !xz_crc_ok(stream.get(6..8)?, stream.get(8..12)?) {
        return None;
    }
    if stopped.reason == "Unsupported SHA-256 checksum (not yet implemented)" {
        // The check is of the first block's data, so its header is the only one read.
        xz_missing_filter(stream.get(12..)?)?;
        return (stream.get(7)? & 0x0f == 0x0a).then_some("a SHA-256 integrity check");
    }
    // The index, which ends where the 12-byte footer starts, has the size of each block. Its
    // CRC-32 doesn't show that the sizes are the blocks' own, so the block they lead to counts only
    // if lzma-rs stopped at its header, having written the data of the blocks before it.
    let footer = stream.get(stream.len().checked_sub(12)?..)?;
    let backward = u32::from_le_bytes(footer.get(4..8)?.try_into().ok()?);
    let index_at = usize::try_from((u64::from(backward) + 1) * 4 + 12).ok().and_then(|size| stream.len().checked_sub(size))?;
    let mut records = stream.get(index_at + 1..)?;
    let (mut at, mut data) = (12usize, 0u64);
    for _ in 0..xz_vli(&mut records).ok()? {
        if let Some((id, name)) = xz_missing_filter(stream.get(at..index_at)?)? {
            // lzma-rs reads a header whole, up to its CRC-32, before it looks at the filters.
            let read = at.checked_add(usize::from(*stream.get(at)?) * 4)?;
            let here = stopped.read == read as u64 && stopped.written == data;
            return (here && stopped.reason == format!("Unknown filter id {id}")).then_some(name);
        }
        let unpadded = usize::try_from(xz_vli(&mut records).ok()?).ok()?;
        at = at.checked_add(unpadded.checked_next_multiple_of(4)?)?;
        data = data.checked_add(xz_vli(&mut records).ok()?)?;
    }
    None
}

#[cfg(feature = "lenient-lzma")]
fn xz_crc_ok(data: &[u8], crc: &[u8]) -> bool {
    crc.try_into().ok().map(u32::from_le_bytes) == Some(crate::lenient::crc32(data))
}

#[cfg(feature = "lenient-lzma")]
/// The first filter the header of `block` declares that lzma-rs lacks: its id and its name.
/// `Some(None)` when there is none, `None` when the header is damaged or the filter has no name here.
fn xz_missing_filter(block: &[u8]) -> Option<Option<(u64, &'static str)>> {
    // Block header: size byte ((n + 1) * 4 bytes in all, CRC-32 last), flags (filter count and
    // optional sizes), sizes, then filter flags. A size byte of 0 is the index: no block.
    let size = usize::from(*block.first()?);
    let (body, crc) = block.get(..(size + 1) * 4)?.split_at_checked(size * 4)?;
    if size == 0 || !xz_crc_ok(body, crc) {
        return None;
    }
    let flags = *body.get(1)?;
    let mut rest = body.get(2..)?;
    for present in [flags & 0x40 != 0, flags & 0x80 != 0] {
        if present {
            xz_vli(&mut rest).ok()?;
        }
    }
    let mut missing = None;
    for _ in 0..=(flags & 0x03) {
        let id = xz_vli(&mut rest).ok()?;
        let properties = usize::try_from(xz_vli(&mut rest).ok()?).ok()?;
        rest = rest.get(properties..)?;
        if missing.is_some() {
            continue; // the decoder stops at the first filter it lacks
        }
        let name = match id {
            0x21 => continue, // LZMA2, the one filter lzma-rs has
            0x03 => "the delta filter",
            0x04 => "the x86 executable filter",
            0x05 => "the PowerPC executable filter",
            0x06 => "the IA-64 executable filter",
            0x07 => "the ARM executable filter",
            0x08 => "the ARM Thumb executable filter",
            0x09 => "the SPARC executable filter",
            0x0a => "the ARM64 executable filter",
            0x0b => "the RISC-V executable filter",
            _ => return None,
        };
        missing = Some((id, name));
    }
    // Only zeros may follow the filters. The decoder stops before it looks at them.
    rest.iter().all(|&byte| byte == 0).then_some(missing)
}

#[cfg(feature = "lenient-lzma")]
/// Find stream boundaries backwards through their checked footer/index sizes, without
/// repeatedly trying the decoder at candidate magic bytes inside compressed data.
fn xz_stream_ranges(input: &[u8], max_out: u64) -> Result<Vec<std::ops::Range<usize>>, DecompressError> {
    let mut ranges = Vec::new();
    let mut end = input.len();
    let mut declared = 0u64;
    while end > 0 {
        let padded_end = end;
        while end > 0 && input.get(end - 1) == Some(&0) {
            end -= 1;
        }
        if end == 0 || !(padded_end - end).is_multiple_of(4) {
            return Err(DecompressError::Corrupt);
        }
        let footer_at = end.checked_sub(12).ok_or(DecompressError::Truncated)?;
        let footer = input.get(footer_at..end).ok_or(DecompressError::Truncated)?;
        let read = crate::lenient::bytes::Reader::new(footer);
        let footer_fields = footer.get(4..10).ok_or(DecompressError::Truncated)?;
        if footer.get(10..) != Some(b"YZ") || read.u32_le(0) != Some(crate::lenient::crc32(footer_fields)) {
            return Err(DecompressError::Corrupt);
        }
        let backward = u64::from(read.u32_le(4).ok_or(DecompressError::Truncated)?);
        let index_len = usize::try_from((backward + 1) * 4).map_err(|_| DecompressError::Corrupt)?;
        let index_at = footer_at.checked_sub(index_len).ok_or(DecompressError::Truncated)?;
        let index = input.get(index_at..footer_at).ok_or(DecompressError::Truncated)?;
        let crc_at = index.len().checked_sub(4).ok_or(DecompressError::Truncated)?;
        let index_read = crate::lenient::bytes::Reader::new(index);
        let index_fields = index.get(..crc_at).ok_or(DecompressError::Truncated)?;
        if index.first() != Some(&0) || index_read.u32_le(crc_at) != Some(crate::lenient::crc32(index_fields)) {
            return Err(DecompressError::Corrupt);
        }
        let mut records = index.get(1..crc_at).ok_or(DecompressError::Corrupt)?;
        let count = xz_vli(&mut records)?;
        if count > (records.len() / 2) as u64 {
            return Err(DecompressError::Corrupt);
        }
        let mut block_bytes = 0usize;
        for _ in 0..count {
            let unpadded = xz_vli(&mut records)?;
            if unpadded == 0 {
                return Err(DecompressError::Corrupt);
            }
            let padded = usize::try_from(unpadded.checked_add(3).ok_or(DecompressError::Corrupt)? & !3).map_err(|_| DecompressError::Corrupt)?;
            block_bytes = block_bytes.checked_add(padded).filter(|bytes| *bytes <= index_at).ok_or(DecompressError::Corrupt)?;
            declared = declared.checked_add(xz_vli(&mut records)?).filter(|size| *size <= max_out).ok_or(DecompressError::TooLarge)?;
        }
        if records.len() > 3 || records.iter().any(|&byte| byte != 0) {
            return Err(DecompressError::Corrupt);
        }
        let start = index_at.checked_sub(block_bytes).and_then(|at| at.checked_sub(12)).ok_or(DecompressError::Corrupt)?;
        let magic_end = start.checked_add(6).ok_or(DecompressError::Corrupt)?;
        if input.get(start..magic_end) != Some(b"\xfd7zXZ\0") {
            return Err(DecompressError::Corrupt);
        }
        ranges.push(start..end);
        end = start;
    }
    if ranges.is_empty() {
        return Err(DecompressError::Corrupt);
    }
    Ok(ranges)
}

#[cfg(feature = "lenient-lzma")]
/// XZ variable-length integers have at most nine bytes and no redundant final zero.
fn xz_vli(input: &mut &[u8]) -> Result<u64, DecompressError> {
    let mut value = 0u64;
    for shift in (0..63).step_by(7) {
        let (&byte, rest) = input.split_first().ok_or(DecompressError::Truncated)?;
        *input = rest;
        value |= u64::from(byte & 0x7f) << shift;
        if byte & 0x80 == 0 {
            return if shift != 0 && byte == 0 { Err(DecompressError::Corrupt) } else { Ok(value) };
        }
    }
    Err(DecompressError::Corrupt)
}

#[cfg(feature = "lenient-lzma")]
/// Decode the property bytes and raw stream of a ZIP method-14 member.
pub(crate) fn lzma_zip(input: &[u8], expected_size: u64, has_end_marker: bool, max_out: u64) -> Result<Vec<u8>, DecompressError> {
    let cap = cap_of(max_out).min(isize::MAX as usize);
    if expected_size > cap as u64 {
        return Err(DecompressError::TooLarge);
    }
    let (properties, stream) = input.split_at_checked(5).ok_or(DecompressError::Truncated)?;
    let [property, d0, d1, d2, d3] = <[u8; 5]>::try_from(properties).map_err(|_| DecompressError::Truncated)?;
    let window_limit = u32::try_from(cap).unwrap_or(u32::MAX).max(4096);
    let dictionary = u32::from_le_bytes([d0, d1, d2, d3]).max(4096).min(window_limit);
    let [d0, d1, d2, d3] = dictionary.to_le_bytes();
    let properties = [property, d0, d1, d2, d3];
    let size = if has_end_marker { None } else { Some(expected_size) };
    let options = lzma_rs::decompress::Options {
        unpacked_size: lzma_rs::decompress::UnpackedSize::UseProvided(size),
        memlimit: Some(dictionary as usize),
        ..Default::default()
    };
    let mut out = CapWrite::new(cap);
    let mut cursor = io::Cursor::new(properties).chain(io::Cursor::new(stream));
    match lzma_rs::lzma_decompress_with_options(&mut cursor, &mut out, &options) {
        Ok(()) if cursor.get_ref().1.position() == stream.len() as u64 => Ok(out.buf),
        Ok(()) => Err(DecompressError::Corrupt),
        Err(_) if out.exceeded => Err(DecompressError::TooLarge),
        Err(lzma_rs::error::Error::HeaderTooShort(_)) => Err(DecompressError::Truncated),
        Err(_) => Err(DecompressError::Corrupt),
    }
}

#[cfg(feature = "lenient-bzip2")]
/// Decompress only the first bzip2 stream, producing at most `max_out` bytes.
///
/// Retains block CRC validation and the decoder's bounded block scratch. Compressed
/// input is borrowed; output is capped before it is appended to the result. As with
/// the previous decoder, the stream-footer combined CRC is not validated.
pub fn bzip2(input: &[u8], max_out: u64) -> Result<Vec<u8>, DecompressError> {
    let reader = bzip2_rs::SliceDecoderReader::new(input).map_err(|_| DecompressError::Corrupt)?;
    read_capped(reader, cap_of(max_out))
}

#[cfg(feature = "lenient-zstd")]
/// Decompress a Zstandard stream, producing at most `max_out` bytes.
pub(crate) fn zstd(mut input: &[u8], max_out: u64) -> Result<Vec<u8>, DecompressError> {
    if input.is_empty() {
        return Err(DecompressError::Corrupt);
    }
    let mut out = CapWrite::new(cap_of(max_out));
    while !input.is_empty() {
        if matches!(input.get(..4), Some([0x50..=0x5f, 0x2a, 0x4d, 0x18])) {
            let header = input.get(4..8).and_then(|s| s.try_into().ok()).ok_or(DecompressError::Truncated)?;
            let len = u32::from_le_bytes(header) as usize;
            input = input.get(8..).and_then(|body| body.get(len..)).ok_or(DecompressError::Truncated)?;
            continue;
        }
        let mut decoder = ruzstd::decoding::StreamingDecoder::new(&mut input).map_err(|_| DecompressError::Corrupt)?;
        if io::copy(&mut decoder, &mut out).is_err() {
            return Err(if out.exceeded { DecompressError::TooLarge } else { DecompressError::Corrupt });
        }
    }
    Ok(out.buf)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lenient::testkit as fx;

    #[cfg(feature = "lenient-lzma")]
    #[test]
    fn xz_round_trip() {
        let c = fx::XZ_FIXTURE;
        assert_eq!(xz(c, 1 << 20).unwrap(), fx::XZ_PLAIN);
        // A tiny cap reports TooLarge, never a partial lie.
        assert_eq!(xz(c, 4), Err(DecompressError::TooLarge.into()));
        // Truncation never panics.
        for len in 0..c.len() {
            let _ = xz(&c[..len], 1 << 20);
        }
    }

    #[cfg(feature = "lenient-lzma")]
    #[test]
    fn xz_concatenated_streams_and_padding_share_one_budget() {
        let input = [fx::XZ_FIXTURE, &[0; 4], fx::XZ_FIXTURE, &[0; 8]].concat();
        let expected = [fx::XZ_PLAIN, fx::XZ_PLAIN].concat();
        assert_eq!(xz(&input, expected.len() as u64).unwrap(), expected);
        assert_eq!(xz(&input, expected.len() as u64 - 1), Err(DecompressError::TooLarge.into()));
        let mut empty = Vec::new();
        lzma_rs::xz_compress(&mut io::Cursor::new(b""), &mut empty).unwrap();
        let with_empty = [&empty[..], fx::XZ_FIXTURE, &empty[..]].concat();
        assert_eq!(xz(&with_empty, fx::XZ_PLAIN.len() as u64).unwrap(), fx::XZ_PLAIN);
        assert!(xz(&empty, 0).unwrap().is_empty());
    }

    /// A reason from the decoder names a feature only when intact headers declare it: a stream
    /// changed to look like it uses one, or damaged before the decoder got there, is damaged.
    #[cfg(feature = "lenient-lzma")]
    #[test]
    fn xz_calls_a_feature_unsupported_only_when_intact_headers_declare_it() {
        assert_eq!(xz(fx::XZ_X86, 100), Err(XzError::Unsupported("the x86 executable filter")));
        assert_eq!(xz(fx::XZ_DELTA, 100), Err(XzError::Unsupported("the delta filter")));
        assert_eq!(xz(fx::XZ_SHA256, 100), Err(XzError::Unsupported("a SHA-256 integrity check")));
        // The check id, the filter id and the first LZMA2 chunk's control byte.
        for (stream, at, value) in [(fx::XZ_X86, 7, 0x0a), (fx::XZ_X86, 14, 0x05), (fx::XZ_SHA256, 24, 0x03)] {
            let mut damaged = stream.to_vec();
            damaged[at] = value;
            assert_eq!(xz(&damaged, 100), Err(DecompressError::Corrupt.into()), "byte {at}");
        }
        // Header padding that isn't zero, or a later filter cut short, under a CRC-32 that fits.
        for (at, value) in [(19, 0x01), (17, 0x7f)] {
            let mut damaged = fx::XZ_X86.to_vec();
            damaged[at] = value;
            let crc = crate::lenient::crc32(&damaged[12..20]);
            damaged[20..24].copy_from_slice(&crc.to_le_bytes());
            assert_eq!(xz(&damaged, 100), Err(DecompressError::Corrupt.into()), "byte {at}");
        }
        // A later block is read too: its filter counts, unless its header or one before it is damaged.
        assert_eq!(xz(fx::XZ_X86_LATER, 100), Err(XzError::Unsupported("the x86 executable filter")));
        let later = fx::XZ_X86_LATER.windows(4).position(|w| w == [0x02, 0x01, 0x04, 0x00]).unwrap();
        for at in [14, 58, later + 3, later + 8] {
            let mut damaged = fx::XZ_X86_LATER.to_vec();
            damaged[at] ^= 0x10;
            assert_eq!(xz(&damaged, 100), Err(DecompressError::Corrupt.into()), "byte {at}");
        }
        // An index with a CRC-32 that fits, whose sizes lead past the second block to the third.
        let mut skipping = fx::XZ_X86_LATER.to_vec();
        let index_at = skipping.len() - 12 - 12;
        skipping[index_at + 2] = 84;
        skipping[index_at + 4] = 20;
        skipping[index_at + 6] = 20;
        let crc = crate::lenient::crc32(&skipping[index_at..index_at + 8]);
        skipping[index_at + 8..index_at + 12].copy_from_slice(&crc.to_le_bytes());
        assert_eq!(xz(&skipping, 100), Err(DecompressError::Corrupt.into()), "the second block's data isn't counted");
        // The same, where the second block's own header is a damaged one with the same filter.
        skipping.copy_within(later..later + 12, 56);
        skipping[56 + 8] ^= 1;
        assert_eq!(xz(&skipping, 100), Err(DecompressError::Corrupt.into()), "lzma-rs stopped in the second block");
        // A later stream is judged by its own headers.
        assert_eq!(xz(&[fx::XZ_FIXTURE, fx::XZ_DELTA].concat(), 100), Err(XzError::Unsupported("the delta filter")));
    }

    #[cfg(feature = "lenient-lzma")]
    #[test]
    fn xz_rejects_incomplete_members_and_nonstandard_padding() {
        for padding in [1, 2, 3, 5] {
            let input = [fx::XZ_FIXTURE, &vec![0; padding]].concat();
            assert!(xz(&input, 1000).is_err());
        }
        assert!(xz(&[&[0; 4][..], fx::XZ_FIXTURE].concat(), 1000).is_err());
        assert!(xz(&[fx::XZ_FIXTURE, b"junk"].concat(), 1000).is_err());
        for missing in 1..fx::XZ_FIXTURE.len() {
            let input = [fx::XZ_FIXTURE, &fx::XZ_FIXTURE[..fx::XZ_FIXTURE.len() - missing]].concat();
            assert!(xz(&input, 1000).is_err(), "missing {missing} bytes");
        }
        for at in [fx::XZ_FIXTURE.len() - 13, fx::XZ_FIXTURE.len() - 12] {
            let mut damaged = fx::XZ_FIXTURE.to_vec();
            damaged[at] ^= 1;
            assert!(xz(&damaged, 1000).is_err());
        }
    }

    #[cfg(feature = "lenient-lzma")]
    #[test]
    fn xz_index_sizes_and_integer_encodings_are_checked() {
        assert_eq!(xz_vli(&mut &[0x80, 0][..]), Err(DecompressError::Corrupt));
        assert_eq!(xz_vli(&mut &[0xff; 10][..]), Err(DecompressError::Corrupt));
        assert_eq!(xz_vli(&mut &[0x81, 1][..]), Ok(129));
        let mut damaged = fx::XZ_FIXTURE.to_vec();
        let footer = damaged.len() - 12;
        let backward = u32::from_le_bytes(damaged[footer + 4..footer + 8].try_into().unwrap());
        let index = footer - (backward as usize + 1) * 4;
        damaged[index + 2] = 0;
        let checksum = crate::lenient::crc32(&damaged[index..footer - 4]);
        damaged[footer - 4..footer].copy_from_slice(&checksum.to_le_bytes());
        assert!(xz(&damaged, 1000).is_err());
    }

    #[cfg(feature = "lenient-bzip2")]
    #[test]
    fn bzip2_round_trip() {
        let c = fx::BZIP2_FIXTURE;
        assert_eq!(bzip2(c, 1 << 20).unwrap(), fx::BZIP2_PLAIN);
        assert_eq!(bzip2(c, 2), Err(DecompressError::TooLarge));
        for len in 0..c.len() {
            let _ = bzip2(&c[..len], 1 << 20);
        }
    }

    #[cfg(feature = "lenient-bzip2")]
    #[test]
    fn expanded_bzip2_blocks_obey_the_decoder_output_budget() {
        let input = include_bytes!("../../tests/fixtures/bzip2/full-block-1.bz2");
        let plain = crate::lenient::tests::full_block_plain(100_000);
        assert_eq!(bzip2(input, plain.len() as u64).unwrap(), plain);
        for cap in [0, 1, plain.len() as u64 - 1] {
            assert_eq!(bzip2(input, cap), Err(DecompressError::TooLarge));
        }
    }

    #[cfg(feature = "lenient-bzip2")]
    #[test]
    fn bzip2_slice_reader_keeps_first_stream_and_integrity_checks() {
        let first = fx::BZIP2_FIXTURE;
        let mut concatenated = first.to_vec();
        concatenated.extend_from_slice(first);
        assert_eq!(crate::lenient::bzip2(&concatenated, fx::BZIP2_PLAIN.len() as u64).unwrap(), fx::BZIP2_PLAIN);
        concatenated.truncate(first.len());
        concatenated.extend_from_slice(b"trailing data");
        assert_eq!(crate::lenient::bzip2(&concatenated, fx::BZIP2_PLAIN.len() as u64).unwrap(), fx::BZIP2_PLAIN);
        for end in 0..first.len() {
            assert_eq!(bzip2(&first[..end], 1 << 20), Err(DecompressError::Corrupt), "prefix {end}");
        }
        let mut bad_crc = first.to_vec();
        bad_crc[10] ^= 1;
        assert_eq!(bzip2(&bad_crc, 1 << 20), Err(DecompressError::Corrupt));
    }

    #[cfg(feature = "lenient-zstd")]
    #[test]
    fn zstd_round_trip() {
        let c = fx::ZSTD_FIXTURE;
        assert_eq!(zstd(c, 1 << 20).unwrap(), fx::ZSTD_PLAIN);
        assert_eq!(zstd(c, 2), Err(DecompressError::TooLarge));
        for len in 0..c.len() {
            let _ = zstd(&c[..len], 1 << 20);
        }
    }

    #[cfg(feature = "lenient-zstd")]
    #[test]
    fn zstandard_members_can_contain_multiple_frames() {
        let frame = fx::ZSTD_FIXTURE;
        let plain = fx::ZSTD_PLAIN;
        let skip = [0x50, 0x2a, 0x4d, 0x18, 3, 0, 0, 0, 1, 2, 3];
        let input = [frame, &skip, frame].concat();
        let expected = [plain, plain].concat();
        assert_eq!(zstd(&input, expected.len() as u64).unwrap(), expected);
        assert_eq!(zstd(&input, plain.len() as u64), Err(DecompressError::TooLarge));
        assert!(zstd(&[frame, &skip[..9]].concat(), u64::MAX).is_err());
        assert!(zstd(&[frame, &frame[..5]].concat(), u64::MAX).is_err());
    }

    #[test]
    fn garbage_never_panics() {
        for seed in 0..64u64 {
            let n = fx::noise(seed, 400);
            #[cfg(feature = "lenient-lzma")]
            let _ = xz(&n, 1 << 20);
            #[cfg(feature = "lenient-bzip2")]
            let _ = bzip2(&n, 1 << 20);
            #[cfg(feature = "lenient-zstd")]
            let _ = zstd(&n, 1 << 20);
            let _ = &n;
        }
    }
}
