//! Old-style JPEG (Compression 6): the first JPEG scheme of TIFF, which scanners and document
//! systems still write. The files that hold real JPEG streams are read by handing those streams to
//! the `tiff` crate as the newer scheme (Compression 7), which stores one stream per strip or tile.
//!
//! # Source
//!
//! TIFF Technical Note 2 (draft, March 17, 1995), which describes the old scheme (TIFF 6.0,
//! Section 22) and its fields, and replaces it with Compression 7.
//! <https://gitlab.com/libtiff/libtiff/-/blob/v4.4.0/html/TIFFTechNote2.html>

use super::tags::F;
use super::{CodecError, File, Ifd, ifd};

const OLD_JPEG: u64 = 6;
const NEW_JPEG: u64 = 7;
const TAG_JPEG_INTERCHANGE_FORMAT: u16 = 513;
const TAG_JPEG_INTERCHANGE_FORMAT_LENGTH: u16 = 514;
const START_OF_IMAGE: &[u8] = &[0xFF, 0xD8];

/// The directory values to replace, as `(tag, value)`, for the `tiff` crate to read directory `dir`
/// as Compression 7. Empty for any other compression.
///
/// Refused: strips that need the tables of the JPEGQTables, JPEGDCTables and JPEGACTables fields,
/// and one stream shared by several strips.
pub(super) fn as_new_jpeg(f: &File<'_>, dir: &Ifd, chunks: u64, (offsets_tag, counts_tag): (u16, u16)) -> Result<Vec<(u16, u64)>, CodecError> {
    if f.tag_uint(dir, ifd::TAG_COMPRESSION) != Some(OLD_JPEG) {
        return Ok(Vec::new());
    }
    let compression = (ifd::TAG_COMPRESSION, NEW_JPEG);
    let starts_stream = |at: u64| usize::try_from(at).ok().and_then(|at| f.b.get(at..)).is_some_and(|b| b.starts_with(START_OF_IMAGE));
    // Looked up once: a directory can have as many entries as an image has strips.
    let (offsets, counts) = (dir.get(offsets_tag), dir.get(counts_tag));
    let value = |entry: Option<&ifd::Entry>, i: u64| entry.and_then(|e| f.uint(e, i));
    if (0..chunks).all(|i| value(offsets, i).is_some_and(starts_stream)) {
        return Ok(vec![compression]);
    }
    // One strip that starts at the scan of the stream, past its headers: read from its start.
    if let (1, Some(stream), Some(scan), Some(scan_len)) = (chunks, f.tag_uint(dir, TAG_JPEG_INTERCHANGE_FORMAT), value(offsets, 0), value(counts, 0))
    {
        let end = f.tag_uint(dir, TAG_JPEG_INTERCHANGE_FORMAT_LENGTH).and_then(|n| stream.checked_add(n)).unwrap_or(scan);
        if starts_stream(stream) && (stream..=end).contains(&scan) {
            let end = end.max(scan.saturating_add(scan_len)).min(f.b.len() as u64);
            return Ok(vec![compression, (offsets_tag, stream), (counts_tag, end.saturating_sub(stream))]);
        }
    }
    Err(CodecError::unsupported(F, "old-style JPEG compression whose strips or tiles are not whole JPEG streams"))
}
