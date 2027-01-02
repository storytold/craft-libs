//! Channel image data codecs: Raw, RLE (PackBits), ZIP, and ZIP with prediction.
//!
//! All decoded data is *planar* bytes in the file's native big-endian sample
//! order: `planes × height × row_bytes` where `row_bytes` depends on depth
//! (depth 1 packs 8 pixels per byte, MSB first).

use std::io::{Read, Write};

use crate::error::{PsdError, Result};
use crate::header::{Version, check_depth, checked_row_bytes, row_bytes};
use crate::io::Reader;

/// An incremental zlib encoder for PSD/PSB channel streams.
///
/// PhotoCraft can encode very large channels a band at a time without keeping the compressed
/// stream's full input or output beside the pixels. `take_output` drains bytes produced so far;
/// call [`finish`](Self::finish) once all channel data has been written.
pub struct ZlibEncoder {
    inner: flate2::write::ZlibEncoder<Vec<u8>>,
}

impl ZlibEncoder {
    /// Starts a zlib stream using the PSD writer's default compression level.
    pub fn new() -> ZlibEncoder {
        ZlibEncoder { inner: flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default()) }
    }

    /// Adds decoded or predicted channel bytes to the stream.
    pub fn write_all(&mut self, bytes: &[u8]) -> Result<()> {
        self.inner.write_all(bytes).map_err(|error| PsdError::Invalid(format!("zlib: {error}")))
    }

    /// Takes the compressed bytes produced so far, leaving the stream ready for more input.
    pub fn take_output(&mut self) -> Vec<u8> {
        std::mem::take(self.inner.get_mut())
    }

    /// Finishes the zlib stream and returns its remaining compressed bytes.
    pub fn finish(self) -> Result<Vec<u8>> {
        self.inner.finish().map_err(|error| PsdError::Invalid(format!("zlib: {error}")))
    }
}

impl Default for ZlibEncoder {
    fn default() -> Self {
        Self::new()
    }
}

/// Maximum number of decoded bytes a single decode call may produce: 8 GiB on
/// 64-bit targets, 2 GiB elsewhere. The decoders whose names end in `_within`
/// take the caller's limit instead.
///
/// The decoders bound their output by their input on their own (RLE expands
/// at most 64x, Raw needs every byte present), so this is a backstop against
/// decompression bombs, not the main guard. It has to fit real PSBs: a
/// 30000² RGB merged image is 2.7 GB, and a 33000² 16-bit layer channel is
/// 2.2 GB, both of which a 2 GiB cap turned into empty layers (photocraft#375).
pub const MAX_DECODED_BYTES: u64 = if cfg!(target_pointer_width = "64") { 8 << 30 } else { 2 << 30 };

/// Compression method stored before channel / image data.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum Compression {
    /// 0: uncompressed.
    Raw,
    /// 1: PackBits RLE with a per-row byte-count table.
    Rle,
    /// 2: zlib without prediction.
    Zip,
    /// 3: zlib with horizontal delta prediction.
    ZipPrediction,
    /// Unknown method; data is preserved but cannot be decoded.
    Unknown(u16),
}

impl Compression {
    /// All four decodable methods.
    pub const ALL: [Compression; 4] = [Compression::Raw, Compression::Rle, Compression::Zip, Compression::ZipPrediction];

    /// From the stored value.
    pub fn from_u16(v: u16) -> Self {
        match v {
            0 => Compression::Raw,
            1 => Compression::Rle,
            2 => Compression::Zip,
            3 => Compression::ZipPrediction,
            v => Compression::Unknown(v),
        }
    }
    /// Stored value.
    pub fn as_u16(self) -> u16 {
        match self {
            Compression::Raw => 0,
            Compression::Rle => 1,
            Compression::Zip => 2,
            Compression::ZipPrediction => 3,
            Compression::Unknown(v) => v,
        }
    }
}

/// PackBits (Apple / TIFF) run-length coding as used by Photoshop RLE.
pub mod packbits {
    use crate::error::{PsdError, Result};

    /// Encodes one row, appending to `out`. Never emits the `-128` no-op.
    pub fn encode(src: &[u8], out: &mut Vec<u8>) {
        // Constant 16-bit samples with different bytes contain only literal packets.
        if src.len() >= 128
            && let Some(&[a, b]) = src.first_chunk::<2>()
            && a != b
        {
            let (blocks, tail) = src.as_chunks::<8>();
            if blocks.iter().all(|v| *v == [a, b, a, b, a, b, a, b]) && tail.iter().zip([a, b].into_iter().cycle()).all(|(&v, p)| v == p) {
                for chunk in src.chunks(128) {
                    out.push((chunk.len() - 1) as u8);
                    out.extend_from_slice(chunk);
                }
                return;
            }
        }
        packets(src, |header, bytes| {
            out.push(header);
            out.extend_from_slice(bytes);
        });
    }

    /// The encoded row length, without allocating or writing its payload.
    pub fn encoded_len(src: &[u8]) -> usize {
        let mut len = 0;
        packets(src, |_, bytes| len += 1 + bytes.len());
        len
    }

    /// Visit PackBits run and literal packets in their deterministic encoding order.
    fn packets(src: &[u8], mut emit: impl FnMut(u8, &[u8])) {
        let n = src.len();
        let mut i = 0;
        while i < n {
            // Length of the run starting at i.
            let mut run = 1;
            while i + run < n && run < 8 && src[i + run] == src[i] {
                run += 1;
            }
            if run == 8 {
                while run + 8 <= 128 && src.get(i + run..).and_then(|s| s.first_chunk::<8>()) == Some(&[src[i]; 8]) {
                    run += 8;
                }
                while i + run < n && run < 128 && src[i + run] == src[i] {
                    run += 1;
                }
            }
            // A literal never stops before a 2-byte run, so any run of >= 2
            // seen here starts a packet boundary: a run packet is never larger.
            if run >= 2 {
                emit((1i16 - run as i16) as i8 as u8, &src[i..i + 1]);
                i += run;
                continue;
            }
            // Literal: extend until a run of >= 3 begins or 128 bytes.
            let start = i;
            let mut len = 0;
            // Short packets keep the scalar scan; lookahead pays only on longer literals.
            while i < n && len < 16 {
                if i + 2 < n && src[i] == src[i + 1] && src[i] == src[i + 2] {
                    break;
                }
                i += 1;
                len += 1;
            }
            if len == 16 {
                while len + 8 <= 128 {
                    let Some(&[a, b, c, d, e, f, g, h, j, k]) = src.get(i..).and_then(|s| s.first_chunk::<10>()) else { break };
                    let word = u64::from_le_bytes([a, b, c, d, e, f, g, h]);
                    let different = (word ^ u64::from_le_bytes([b, c, d, e, f, g, h, j])) | (word ^ u64::from_le_bytes([c, d, e, f, g, h, j, k]));
                    // A zero byte marks a triple; scalar scanning keeps the first boundary.
                    if different.wrapping_sub(0x0101010101010101) & !different & 0x8080808080808080 != 0 {
                        break;
                    }
                    i += 8;
                    len += 8;
                }
                while i < n && len < 128 {
                    if i + 2 < n && src[i] == src[i + 1] && src[i] == src[i + 2] {
                        break;
                    }
                    i += 1;
                    len += 1;
                }
            }
            emit((len - 1) as u8, &src[start..start + len]);
        }
    }

    /// Returns the encoded form of `src`.
    pub fn encode_vec(src: &[u8]) -> Vec<u8> {
        let mut v = Vec::with_capacity(src.len() + src.len() / 128 + 1);
        encode(src, &mut v);
        v
    }

    /// Decodes `src` into exactly `expected` bytes appended to `out`.
    ///
    /// Errors if the input is exhausted early or a packet would overflow the
    /// row. Trailing input after the row is complete is ignored except for
    /// `-128` no-op bytes (which are always permitted). Errors, rather than
    /// overflowing, when `out.len() + expected` does not fit in `usize`.
    pub(crate) fn decode_into(src: &[u8], expected: usize, out: &mut Vec<u8>) -> Result<()> {
        decode_row(src, expected, out, false)
    }

    /// Appends a recovery row: complete oversized packets are clipped and a short
    /// row is zero-padded. Truncated packet payloads still fail; trailing packets
    /// after the row is full are ignored. Strict decoding remains the default.
    ///
    /// Appended row bytes are bounded by `max_row_bytes` and the PSD decoded-size
    /// limit; callers enforce their aggregate image budget. Allocation is fallible.
    /// Existing output is retained; an error may leave a partially appended row.
    pub fn decode_padded_into(src: &[u8], expected: usize, max_row_bytes: usize, out: &mut Vec<u8>) -> Result<()> {
        if expected > max_row_bytes || expected as u64 > super::MAX_DECODED_BYTES {
            return Err(PsdError::LimitExceeded("PackBits recovery row exceeds limit"));
        }
        out.len().checked_add(expected).ok_or(PsdError::LimitExceeded("PackBits output length overflows usize"))?;
        out.try_reserve_exact(expected).map_err(|_| PsdError::OutOfMemory("PackBits recovery row allocation failed"))?;
        decode_row(src, expected, out, true)
    }

    /// Decodes a strict PackBits row directly into caller-owned storage, without allocating.
    ///
    /// The output must be filled exactly: short input, truncated packets and packets that
    /// overflow the row are errors. Trailing bytes after the row is full are ignored, as by
    /// [`decode`]. An error may leave a decoded prefix in `out`; its remaining bytes are unchanged.
    pub fn decode_to_slice(src: &[u8], out: &mut [u8]) -> Result<()> {
        let mut offset: usize = 0;
        decode_packets(src, out.len(), false, |packet| {
            let len = packet.len();
            // The walker caps each packet by the remaining row, before exposing it here.
            let end = offset.checked_add(len).ok_or(PsdError::LimitExceeded("PackBits output offset overflow"))?;
            let dst = out.get_mut(offset..end).ok_or(PsdError::LimitExceeded("PackBits output slice overflow"))?;
            match packet {
                RowPacket::Literal(bytes) => dst.copy_from_slice(bytes),
                RowPacket::Fill(value, _) => dst.fill(value),
            }
            offset = end;
            Ok(())
        })
    }

    enum RowPacket<'a> {
        Literal(&'a [u8]),
        Fill(u8, usize),
    }

    impl RowPacket<'_> {
        fn len(&self) -> usize {
            match self {
                Self::Literal(bytes) => bytes.len(),
                Self::Fill(_, len) => *len,
            }
        }
    }

    fn decode_row(src: &[u8], expected: usize, out: &mut Vec<u8>, padded: bool) -> Result<()> {
        out.len().checked_add(expected).ok_or(PsdError::LimitExceeded("PackBits output length overflows usize"))?;
        decode_packets(src, expected, padded, |packet| {
            match packet {
                RowPacket::Literal(bytes) => out.extend_from_slice(bytes),
                RowPacket::Fill(value, len) => out.extend(std::iter::repeat_n(value, len)),
            }
            Ok(())
        })
    }

    // One packet walker serves strict Vec, strict slice and padded recovery decoding. It
    // validates the complete payload before clipping or emitting, preserving recovery errors.
    fn decode_packets(src: &[u8], expected: usize, padded: bool, mut emit: impl FnMut(RowPacket<'_>) -> Result<()>) -> Result<()> {
        let mut remaining = expected;
        let mut i = 0;
        while remaining > 0 {
            let Some(&h) = src.get(i) else {
                if padded {
                    emit(RowPacket::Fill(0, remaining))?;
                    break;
                }
                return Err(PsdError::Decompress("PackBits row ended early".into()));
            };
            i += 1;
            let h = h as i8;
            if h >= 0 {
                let len = h as usize + 1;
                let Some(lit) = i.checked_add(len).and_then(|end| src.get(i..end)) else {
                    return Err(PsdError::Decompress("PackBits literal truncated".into()));
                };
                if !padded && len > remaining {
                    return Err(PsdError::Decompress("PackBits literal overflows row".into()));
                }
                let take = len.min(remaining);
                emit(RowPacket::Literal(&lit[..take]))?;
                remaining -= take;
                i += len;
            } else if h != -128 {
                let len = (1 - h as isize) as usize;
                let Some(&b) = src.get(i) else {
                    return Err(PsdError::Decompress("PackBits run truncated".into()));
                };
                i += 1;
                if !padded && len > remaining {
                    return Err(PsdError::Decompress("PackBits run overflows row".into()));
                }
                let take = len.min(remaining);
                emit(RowPacket::Fill(b, take))?;
                remaining -= take;
            }
        }
        Ok(())
    }

    /// Decodes into a new vector of exactly `expected` bytes.
    pub fn decode(src: &[u8], expected: usize) -> Result<Vec<u8>> {
        let mut v = Vec::with_capacity(expected.min(src.len().saturating_mul(64)));
        decode_into(src, expected, &mut v)?;
        Ok(v)
    }
}

/// Geometry of a set of planes to encode/decode.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PlaneLayout {
    /// Number of planes (1 for a layer channel, channel count for the merged image).
    pub planes: usize,
    /// Pixels per row.
    pub width: usize,
    /// Rows per plane.
    pub height: usize,
    /// Bits per sample (1, 8, 16, 32).
    pub depth: u16,
    /// PSD vs PSB (affects RLE count width).
    pub version: Version,
}

impl PlaneLayout {
    /// Bytes per row. For unsupported depths, counts whole bytes per sample with a minimum of one.
    pub fn row_bytes(&self) -> usize {
        row_bytes(self.width, self.depth)
    }
    /// Total rows over all planes.
    pub fn rows(&self) -> Result<usize> {
        self.planes.checked_mul(self.height).ok_or(PsdError::LimitExceeded("row count overflow"))
    }
    /// Total decoded bytes without the [`MAX_DECODED_BYTES`] cap. An error for a depth other than
    /// 1, 8, 16 or 32, also when there are no pixels.
    pub fn total_bytes(&self) -> Result<u64> {
        check_depth(self.depth)?;
        checked_row_bytes(self.width, self.depth)
            .and_then(|row| (self.planes as u64).checked_mul(self.height as u64)?.checked_mul(row as u64))
            .ok_or(PsdError::LimitExceeded("decoded size overflow"))
    }

    /// Total decoded bytes, checked against [`MAX_DECODED_BYTES`].
    pub fn decoded_len(&self) -> Result<usize> {
        self.decoded_len_within(MAX_DECODED_BYTES)
    }

    /// Total decoded bytes, checked against `max_bytes`, which may be above or below
    /// [`MAX_DECODED_BYTES`].
    pub fn decoded_len_within(&self, max_bytes: u64) -> Result<usize> {
        let total = self.total_bytes()?;
        if total > max_bytes {
            return Err(PsdError::LimitExceeded("decoded channel data exceeds the decoded-byte limit"));
        }
        usize::try_from(total).map_err(|_| PsdError::LimitExceeded("decoded size exceeds address space"))
    }
    fn count_size(&self) -> usize {
        if self.version.is_psb() { 4 } else { 2 }
    }
}

/// Decodes planar data (excluding the 2-byte compression field) of at most [`MAX_DECODED_BYTES`].
pub fn decode_planes(compression: Compression, data: &[u8], layout: &PlaneLayout) -> Result<Vec<u8>> {
    decode_planes_within(compression, data, layout, MAX_DECODED_BYTES)
}

/// [`decode_planes`] with the caller's limit on the decoded bytes in place of
/// [`MAX_DECODED_BYTES`].
pub fn decode_planes_within(compression: Compression, data: &[u8], layout: &PlaneLayout, max_bytes: u64) -> Result<Vec<u8>> {
    let total = layout.decoded_len_within(max_bytes)?;
    match compression {
        Compression::Raw => {
            if data.len() < total {
                return Err(PsdError::UnexpectedEof { offset: data.len(), needed: total - data.len() });
            }
            let mut out = Vec::new();
            out.try_reserve_exact(total).map_err(|_| PsdError::OutOfMemory("not enough memory for the decoded channel data"))?;
            out.extend_from_slice(&data[..total]);
            Ok(out)
        }
        Compression::Rle => decode_rle(data, layout, total),
        Compression::Zip => inflate_checked(data, total as u64, true),
        Compression::ZipPrediction => {
            let mut v = inflate_checked(data, total as u64, true)?;
            unpredict(&mut v, layout)?;
            Ok(v)
        }
        Compression::Unknown(c) => Err(PsdError::Unsupported(format!("compression method {c}"))),
    }
}

/// Bytes a PSD RLE stream (two-byte row counts) of `rows` rows grows by when written as PSB
/// (four-byte row counts); an error when `data` is too short to hold the count table.
pub(crate) fn rle_widening(data: &[u8], rows: usize) -> Result<u64> {
    rle_widening_len(data.len() as u64, rows)
}

/// [`rle_widening`] from the stream's length alone, so data still in its source (or staged on
/// the scratch disk) is not read to measure it.
pub(crate) fn rle_widening_len(len: u64, rows: usize) -> Result<u64> {
    let table = rows.checked_mul(2).ok_or(PsdError::LimitExceeded("row count overflow"))? as u64;
    if len < table {
        let offset = usize::try_from(len).unwrap_or(usize::MAX);
        return Err(PsdError::UnexpectedEof { offset, needed: usize::try_from(table - len).unwrap_or(usize::MAX) });
    }
    Ok(table)
}

/// Encodes planar data (excluding the 2-byte compression field).
pub fn encode_planes(compression: Compression, decoded: &[u8], layout: &PlaneLayout) -> Result<Vec<u8>> {
    let total = layout.decoded_len()?;
    if decoded.len() != total {
        return Err(PsdError::invalid(format!("decoded buffer has {} bytes, layout requires {}", decoded.len(), total)));
    }
    match compression {
        Compression::Raw => Ok(decoded.to_vec()),
        Compression::Rle => encode_rle(decoded, layout),
        Compression::Zip => zip_compress(decoded),
        Compression::ZipPrediction => {
            let mut v = decoded.to_vec();
            predict(&mut v, layout)?;
            zip_compress(&v)
        }
        Compression::Unknown(c) => Err(PsdError::Unsupported(format!("compression method {c}"))),
    }
}

/// Validates encoded sizes and, for ZIP, the complete stream and checksum.
///
/// A ZIP stream whose declared size is over [`MAX_DECODED_BYTES`] is not
/// decompressed at all (photocraft#2926): [`decode_planes`] refuses that layout with
/// `LimitExceeded` anyway, so inflating it here would only be work on an
/// untrusted file before the same error. The bytes are kept verbatim, like an
/// unknown compression method, so a layered file whose merged composite is
/// too large still opens; [`decode_planes_within`] checks the stream when a
/// caller allows its size.
pub(crate) fn validate_planes(compression: Compression, data: &[u8], layout: &PlaneLayout) -> Result<()> {
    let total = layout.total_bytes()?;
    match compression {
        Compression::Raw => {
            if (data.len() as u64) < total {
                return Err(PsdError::UnexpectedEof { offset: data.len(), needed: usize::try_from(total - data.len() as u64).unwrap_or(usize::MAX) });
            }
            Ok(())
        }
        Compression::Rle => {
            let rows = layout.rows()?;
            let mut r = Reader::new(data);
            r.check_count(rows as u64, layout.count_size() as u64)?;
            let mut sum: u64 = 0;
            for _ in 0..rows {
                sum += read_count(&mut r, layout.version)? as u64;
            }
            if sum > r.remaining() as u64 {
                return Err(PsdError::UnexpectedEof {
                    offset: data.len(),
                    needed: usize::try_from(sum - r.remaining() as u64).unwrap_or(usize::MAX),
                });
            }
            Ok(())
        }
        Compression::Zip | Compression::ZipPrediction if total > MAX_DECODED_BYTES => Ok(()),
        Compression::Zip | Compression::ZipPrediction => inflate_checked(data, total, false).map(|_| ()),
        Compression::Unknown(_) => Ok(()),
    }
}

#[cfg(test)]
thread_local! {
    /// ZIP streams inflated on this thread (tests count passes over the merged image).
    pub(crate) static INFLATES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

// Keep only the requested pixels, but consume the trailer to verify Adler-32.
// A bounded surplus tolerates padding without unbounded decompression work.
/// The extra output buffer held during ZIP decoding, apart from the resulting channel bytes.
pub(crate) fn inflate_buffer_len(expected: u64) -> u64 {
    expected.saturating_add(1).clamp(8192, 1 << 20)
}

fn inflate_checked(data: &[u8], expected: u64, keep: bool) -> Result<Vec<u8>> {
    const OOM: PsdError = PsdError::OutOfMemory("not enough memory for the decoded channel data");
    #[cfg(test)]
    INFLATES.with(|n| n.set(n.get() + 1));
    let mut decoder = flate2::Decompress::new(true);
    let mut out = Vec::new();
    if keep {
        out.try_reserve_exact(expected.min(data.len().saturating_mul(1032) as u64) as usize).map_err(|_| OOM)?;
    }
    let mut buf = vec![0; inflate_buffer_len(expected) as usize];
    loop {
        let before = (decoder.total_in(), decoder.total_out());
        let input = data.get(before.0 as usize..).ok_or_else(|| PsdError::Decompress("zlib input overflow".into()))?;
        let status = decoder.decompress(input, &mut buf, flate2::FlushDecompress::None).map_err(|e| PsdError::Decompress(e.to_string()))?;
        let got = decoder.total_out();
        if got > expected.saturating_add(1 << 20) {
            return Err(PsdError::LimitExceeded("zlib output exceeds the declared size and padding allowance"));
        }
        if keep {
            let n = (got - before.1).min(expected.saturating_sub(out.len() as u64)) as usize;
            out.try_reserve(n).map_err(|_| OOM)?;
            out.extend_from_slice(buf.get(..n).ok_or_else(|| PsdError::Decompress("zlib output overflow".into()))?);
        }
        if status == flate2::Status::StreamEnd {
            if got < expected {
                return Err(PsdError::Decompress(format!("zlib stream produced {got} of {expected} bytes")));
            }
            return Ok(out);
        }
        if before == (decoder.total_in(), got) {
            return Err(PsdError::Decompress("incomplete zlib stream".into()));
        }
    }
}

fn read_count(r: &mut Reader<'_>, v: Version) -> Result<usize> {
    Ok(if v.is_psb() { r.u32()? as usize } else { r.u16()? as usize })
}

/// Reads `rows` RLE byte-count entries (`u16` for PSD, `u32` for PSB) from `data`,
/// returning the parsed counts and the remaining row-payload slice.
pub fn read_rle_row_counts(data: &[u8], rows: usize, version: Version) -> Result<(Vec<usize>, &[u8])> {
    let mut r = Reader::new(data);
    let count_size = if version.is_psb() { 4 } else { 2 };
    r.check_count(rows as u64, count_size as u64)?;
    let mut counts = Vec::with_capacity(rows);
    for _ in 0..rows {
        counts.push(read_count(&mut r, version)?);
    }
    Ok((counts, r.peek_rest()))
}

fn decode_rle(data: &[u8], layout: &PlaneLayout, total: usize) -> Result<Vec<u8>> {
    let rows = layout.rows()?;
    let rb = layout.row_bytes();
    let (counts, rest) = read_rle_row_counts(data, rows, layout.version)?;
    let mut r = Reader::new(rest);
    // PackBits expands at most 64x (2 input bytes -> 128 output bytes).
    if (total as u64) > (r.remaining() as u64).saturating_mul(64) {
        return Err(PsdError::Decompress("RLE data too short for declared size".into()));
    }
    // Up to the caller's limit: report a machine without that much memory instead of aborting.
    let mut out = Vec::new();
    out.try_reserve_exact(total).map_err(|_| PsdError::OutOfMemory("not enough memory for the decoded channel data"))?;
    for c in counts {
        let row = r.bytes(c)?;
        packbits::decode_into(row, rb, &mut out)?;
    }
    Ok(out)
}

/// Encode independent row chunks and join their count tables and payloads in order.
fn encode_rle(decoded: &[u8], layout: &PlaneLayout) -> Result<Vec<u8>> {
    let rows = layout.rows()?;
    if rows == 0 {
        return Ok(Vec::new());
    }
    let rb = layout.row_bytes();
    let cs = layout.count_size();
    let threads = if cfg!(target_arch = "wasm32") { 1 } else { std::thread::available_parallelism().map_or(1, |v| v.get()).clamp(1, 32) };
    let step = rows.div_ceil(threads).max(1);
    let ranges: Vec<_> = (0..rows).step_by(step).map(|start| start..start.saturating_add(step).min(rows)).collect();
    // Scan packets once. Each worker owns its count table and payload; joining copies each
    // payload once, trading temporary encoded bytes for the former second packet scan.
    let mut chunks: Vec<_> = map_chunks(threads, ranges.clone(), |range| -> Result<Vec<u8>> {
        let table = range.len().checked_mul(cs).ok_or(PsdError::LimitExceeded("RLE table overflow"))?;
        let hint =
            if cfg!(target_arch = "wasm32") { table } else { table.saturating_add(range.len().saturating_mul(rb.saturating_add(rb.div_ceil(128)))) };
        encode_rle_chunk(decoded, layout, range, hint)
    })?
    .into_iter()
    .collect::<Result<_>>()?;
    if chunks.len() == 1 {
        return Ok(chunks.remove(0).into_boxed_slice().into_vec());
    }
    let total = chunks.iter().try_fold(0usize, |n, c| n.checked_add(c.len()).ok_or(PsdError::LimitExceeded("RLE size overflow")))?;
    let table = rows.checked_mul(cs).ok_or(PsdError::LimitExceeded("RLE table overflow"))?;
    let mut out = Vec::new();
    out.try_reserve_exact(total).map_err(|_| PsdError::OutOfMemory("not enough memory for encoded RLE"))?;
    out.resize(table, 0);
    for (range, chunk) in ranges.into_iter().zip(chunks) {
        let counts = range.len() * cs;
        out[range.start * cs..range.end * cs].copy_from_slice(&chunk[..counts]);
        out.extend_from_slice(&chunk[counts..]);
    }
    Ok(out)
}

/// Encode one worker's rows, measuring packets only when the spare capacity cannot bound them.
fn encode_rle_chunk(decoded: &[u8], layout: &PlaneLayout, range: std::ops::Range<usize>, hint: usize) -> Result<Vec<u8>> {
    const OOM: PsdError = PsdError::OutOfMemory("not enough memory for encoded RLE");
    let rb = layout.row_bytes();
    let cs = layout.count_size();
    let table = range.len().checked_mul(cs).ok_or(PsdError::LimitExceeded("RLE table overflow"))?;
    let mut out = Vec::new();
    out.try_reserve_exact(hint.max(table)).or_else(|_| out.try_reserve_exact(table)).map_err(|_| OOM)?;
    out.resize(table, 0);
    let row_bound = rb.saturating_add(rb.div_ceil(128));
    for (i, row) in range.enumerate() {
        let src = &decoded[row * rb..(row + 1) * rb];
        if out.capacity() - out.len() < row_bound {
            let needed = packbits::encoded_len(src);
            out.try_reserve(needed).or_else(|_| out.try_reserve_exact(needed)).map_err(|_| OOM)?;
        }
        let start = out.len();
        packbits::encode(src, &mut out);
        let n = out.len() - start;
        let count = &mut out[i * cs..(i + 1) * cs];
        if cs == 2 {
            count.copy_from_slice(&u16::try_from(n).map_err(|_| PsdError::LimitExceeded("RLE row exceeds 65535 bytes (use PSB)"))?.to_be_bytes());
        } else {
            count.copy_from_slice(&u32::try_from(n).map_err(|_| PsdError::LimitExceeded("RLE row too large"))?.to_be_bytes());
        }
    }
    Ok(out)
}

/// Ordered work on the caller's pool, including nested channel and row encoding.
fn map_chunks<T: Send, R: Send>(threads: usize, items: Vec<T>, f: impl Fn(T) -> R + Sync) -> Result<Vec<R>> {
    if threads == 1 {
        return Ok(items.into_iter().map(f).collect());
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        use rayon::prelude::*;
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| items.into_par_iter().map(&f).collect()))
            .map_err(|_| PsdError::LimitExceeded("an RLE worker panicked"))
    }
    #[cfg(target_arch = "wasm32")]
    Ok(items.into_iter().map(f).collect())
}

/// zlib-compresses `data` at the default level.
pub fn zip_compress(data: &[u8]) -> Result<Vec<u8>> {
    #[cfg(not(target_arch = "wasm32"))]
    let mut e = zip_encoder();
    #[cfg(target_arch = "wasm32")]
    let mut e = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
    e.write_all(data).map_err(|_| PsdError::LimitExceeded("zip compression failed"))?;
    #[cfg(not(target_arch = "wasm32"))]
    {
        e.try_finish().map_err(|_| PsdError::LimitExceeded("zip compression failed"))?;
        let output = std::mem::take(e.get_mut());
        // Return only the finished codec; the slot stays empty during compression.
        let _ = ZIP_ENCODER.try_with(|slot| slot.set(Some(e)));
        Ok(output.into_vec())
    }
    #[cfg(target_arch = "wasm32")]
    {
        e.finish().map_err(|_| PsdError::LimitExceeded("zip compression failed"))
    }
}

#[cfg(not(target_arch = "wasm32"))]
thread_local! {
    /// One finished codec per thread; encoded output moves out before it is retained.
    static ZIP_ENCODER: std::cell::Cell<Option<flate2::write::ZlibEncoder<ZipOutput>>> = const { std::cell::Cell::new(None) };
}

/// Reset a thread's finished encoder without reallocating its fixed-size working buffers.
/// Nested calls and thread teardown can use a fresh encoder without accessing a busy slot.
#[cfg(not(target_arch = "wasm32"))]
fn zip_encoder() -> flate2::write::ZlibEncoder<ZipOutput> {
    if let Some(mut encoder) = ZIP_ENCODER.try_with(std::cell::Cell::take).ok().flatten()
        && encoder.reset(ZipOutput::default()).is_ok()
    {
        return encoder;
    }
    flate2::write::ZlibEncoder::new(ZipOutput::default(), flate2::Compression::default())
}

/// Bounded native output blocks avoid reallocating large ZIP buffers as they grow.
#[cfg(not(target_arch = "wasm32"))]
#[derive(Default)]
struct ZipOutput {
    blocks: Vec<Vec<u8>>,
    current: Vec<u8>,
}

#[cfg(not(target_arch = "wasm32"))]
impl std::io::Write for ZipOutput {
    /// Accept all input bytes into bounded output blocks without reserving raw image size.
    fn write(&mut self, mut bytes: &[u8]) -> std::io::Result<usize> {
        let len = bytes.len();
        while !bytes.is_empty() {
            if self.current.len() == self.current.capacity() {
                if !self.current.is_empty() {
                    self.blocks.push(std::mem::take(&mut self.current));
                }
                self.current = Vec::with_capacity(if self.blocks.is_empty() { 8192 } else { 256 << 10 });
            }
            let part = &mut self.current;
            let (head, rest) = bytes.split_at((part.capacity() - part.len()).min(bytes.len()));
            part.extend_from_slice(head);
            bytes = rest;
        }
        Ok(len)
    }

    /// Complete a no-op flush because every write is already retained in memory.
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

#[cfg(not(target_arch = "wasm32"))]
impl ZipOutput {
    /// Join encoded ZIP blocks into one vector sized to the compressed payload.
    fn into_vec(mut self) -> Vec<u8> {
        self.blocks.push(self.current);
        if self.blocks.len() == 1 {
            return self.blocks.pop().unwrap_or_default().into_boxed_slice().into_vec();
        }
        let len = self.blocks.iter().fold(0usize, |n, c| n.saturating_add(c.len()));
        let mut out = Vec::with_capacity(len);
        for part in self.blocks {
            out.extend_from_slice(&part);
        }
        out
    }
}

/// Decompresses a zlib stream, requiring at least `expected` output bytes and
/// returning exactly `expected`.
///
/// The output is reserved fallibly and read in chunks, never past `expected`
/// bytes, so a stream declaring a huge size reports an error on a machine
/// without that much memory instead of aborting.
pub fn zip_decompress(data: &[u8], expected: usize) -> Result<Vec<u8>> {
    const OOM: PsdError = PsdError::OutOfMemory("not enough memory for the decoded channel data");
    const CHUNK: usize = 1 << 20;
    let mut dec = flate2::read::ZlibDecoder::new(data).take(u64::try_from(expected).unwrap_or(u64::MAX));
    let mut out = Vec::new();
    // Deflate expands at most ~1032:1, so this is the most a valid stream can need.
    out.try_reserve_exact(expected.min(data.len().saturating_mul(1032))).map_err(|_| OOM)?;
    let mut buf = vec![0u8; CHUNK.min(expected).max(1)];
    loop {
        let n = match dec.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => n,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(PsdError::Decompress(e.to_string())),
        };
        let chunk = buf.get(..n).ok_or_else(|| PsdError::Decompress("zlib reader overran its buffer".into()))?;
        out.try_reserve(n).map_err(|_| OOM)?;
        out.extend_from_slice(chunk);
    }
    if out.len() < expected {
        return Err(PsdError::Decompress(format!("zlib stream produced {} of {} bytes", out.len(), expected)));
    }
    Ok(out)
}

/// Decompresses a zlib stream up to `limit` output bytes, verifying the zlib trailer
/// when the stream ends within `limit`.
///
/// Unlike [`zip_decompress`], a stream that ends cleanly with fewer than `limit` bytes
/// returns the bytes produced so far so callers can apply their own recovery (such as
/// zero-padding a short layer channel). Corrupt streams, bad Adler-32 checksums, or
/// streams that produce more than `limit` bytes return an error.
pub fn zip_decompress_up_to(data: &[u8], limit: usize) -> Result<Vec<u8>> {
    const OOM: PsdError = PsdError::OutOfMemory("not enough memory for the decoded channel data");
    let mut decoder = flate2::Decompress::new(true);
    let mut out = Vec::new();
    out.try_reserve_exact(limit.min(data.len().saturating_mul(1032))).map_err(|_| OOM)?;
    let mut buf = vec![0u8; limit.clamp(8192, 1 << 20)];
    loop {
        let before = (decoder.total_in(), decoder.total_out());
        let input = data.get(before.0 as usize..).ok_or_else(|| PsdError::Decompress("zlib input overflow".into()))?;
        let status = decoder.decompress(input, &mut buf, flate2::FlushDecompress::None).map_err(|e| PsdError::Decompress(e.to_string()))?;
        let got = decoder.total_out();
        if got > limit as u64 {
            return Err(PsdError::LimitExceeded("zlib output exceeds caller limit"));
        }
        let n = (got - before.1) as usize;
        out.try_reserve(n).map_err(|_| OOM)?;
        out.extend_from_slice(buf.get(..n).ok_or_else(|| PsdError::Decompress("zlib output overflow".into()))?);
        if status == flate2::Status::StreamEnd {
            return Ok(out);
        }
        if before == (decoder.total_in(), got) {
            return Err(PsdError::Decompress("incomplete zlib stream".into()));
        }
    }
}

/// Staged access to a sequence of encoded image planes (e.g. a single layer channel or
/// a multi-plane merged image).
///
/// Unlike [`decode_planes`], this lets callers:
/// - borrow uncompressed (`Raw`) planes directly from the input slice without copying,
/// - read only a prefix of `total_planes` (for example skipping trailing spot channels),
/// - supply their own per-plane allocation, memory budget, and RLE/ZIP recovery policy.
#[derive(Debug, Clone)]
pub enum PlaneStream<'a> {
    /// Uncompressed planes: each [`Self::next_raw_plane`] borrows `plane_bytes` from `rest`.
    Raw {
        /// Remaining unread bytes.
        rest: &'a [u8],
    },
    /// PackBits RLE planes: `counts` holds `total_planes * height` row byte counts, followed by `rest`.
    Rle {
        /// Per-row byte counts for all planes, plane after plane.
        counts: Vec<usize>,
        /// Remaining unread row payload bytes.
        rest: &'a [u8],
    },
    /// Inflated ZIP data holding consecutive planes.
    Zip {
        /// Inflated bytes (at most `zip_limit`).
        data: Vec<u8>,
    },
}

impl<'a> PlaneStream<'a> {
    /// Prepares a plane stream from `data` (positioned immediately after the 2-byte compression field).
    ///
    /// For RLE, reads the `total_planes * height` row-count table. For ZIP/ZIP-with-prediction,
    /// invokes `before_zip(zip_limit)` (allowing callers to charge a memory budget before
    /// allocation) and inflates up to `zip_limit` bytes via [`zip_decompress_up_to`].
    pub fn open(
        compression: Compression,
        data: &'a [u8],
        total_planes: usize,
        height: usize,
        version: Version,
        zip_limit: usize,
        before_zip: impl FnOnce(usize) -> Result<()>,
    ) -> Result<Self> {
        match compression {
            Compression::Raw => Ok(Self::Raw { rest: data }),
            Compression::Rle => {
                let total_rows = total_planes.checked_mul(height).ok_or(PsdError::LimitExceeded("row count overflow"))?;
                let (counts, rest) = read_rle_row_counts(data, total_rows, version)?;
                Ok(Self::Rle { counts, rest })
            }
            Compression::Zip | Compression::ZipPrediction => {
                before_zip(zip_limit)?;
                Ok(Self::Zip { data: zip_decompress_up_to(data, zip_limit)? })
            }
            Compression::Unknown(c) => Err(PsdError::Unsupported(format!("compression method {c}"))),
        }
    }

    /// Borrows the next `plane_bytes` from a `Raw` stream, advancing past it.
    pub fn next_raw_plane(&mut self, plane_bytes: usize) -> Result<&'a [u8]> {
        let Self::Raw { rest } = self else {
            return Err(PsdError::invalid("expected raw plane stream"));
        };
        if rest.len() < plane_bytes {
            return Err(PsdError::UnexpectedEof { offset: rest.len(), needed: plane_bytes - rest.len() });
        }
        let (head, tail) = rest.split_at(plane_bytes);
        *rest = tail;
        Ok(head)
    }

    /// Decodes `height` RLE rows of `plane_index` into `out`, advancing past their payload bytes.
    ///
    /// When `padded` is true, uses [`packbits::decode_padded_into`] (zero-padding short rows and
    /// clipping oversized packets); otherwise uses strict PackBits decoding.
    pub fn next_rle_plane_into(&mut self, plane_index: usize, row_bytes: usize, height: usize, padded: bool, out: &mut Vec<u8>) -> Result<()> {
        let Self::Rle { counts, rest } = self else {
            return Err(PsdError::invalid("expected RLE plane stream"));
        };
        let base = plane_index.checked_mul(height).ok_or(PsdError::LimitExceeded("row count overflow"))?;
        for row in 0..height {
            let n = *counts.get(base + row).ok_or(PsdError::UnexpectedEof { offset: 0, needed: 1 })?;
            if rest.len() < n {
                return Err(PsdError::UnexpectedEof { offset: rest.len(), needed: n - rest.len() });
            }
            let (src, tail) = rest.split_at(n);
            *rest = tail;
            if padded {
                packbits::decode_padded_into(src, row_bytes, row_bytes, out)?;
            } else {
                packbits::decode_into(src, row_bytes, out)?;
            }
        }
        Ok(())
    }

    /// Returns a mutable slice of `plane_bytes` for `plane_index` in a `Zip` stream.
    pub fn zip_plane_mut(&mut self, plane_index: usize, plane_bytes: usize) -> Result<&mut [u8]> {
        let Self::Zip { data } = self else {
            return Err(PsdError::invalid("expected ZIP plane stream"));
        };
        let start = plane_index.checked_mul(plane_bytes).ok_or(PsdError::LimitExceeded("plane offset overflow"))?;
        let end = start.checked_add(plane_bytes).ok_or(PsdError::LimitExceeded("plane offset overflow"))?;
        let len = data.len();
        data.get_mut(start..end).ok_or(PsdError::UnexpectedEof { offset: len, needed: end.saturating_sub(len) })
    }
}

/// Applies horizontal delta prediction in place (encoder side).
///
/// * 1/8-bit: byte-wise delta per row.
/// * 16-bit: big-endian u16 sample delta per row.
/// * 32-bit: each row's samples are split into four byte planes (MSB plane
///   first) and the resulting row is byte-wise delta coded, as Photoshop does.
pub fn predict(buf: &mut [u8], layout: &PlaneLayout) -> Result<()> {
    check_depth(layout.depth)?;
    let rb = layout.row_bytes();
    if rb == 0 {
        return Ok(());
    }
    #[cfg(not(target_arch = "wasm32"))]
    if buf.len() >= 1 << 20 {
        use rayon::prelude::*;
        let threads = rayon::current_num_threads().min(32);
        let rows = buf.len() / rb;
        let step = rows.div_ceil(threads).max(1) * rb;
        return buf[..rows * rb].par_chunks_mut(step).try_for_each(|part| predict_rows(part, layout));
    }
    predict_rows(buf, layout)
}

/// Apply per-row prediction, reusing scratch for float byte-plane shuffling.
fn predict_rows(buf: &mut [u8], layout: &PlaneLayout) -> Result<()> {
    let rb = layout.row_bytes();
    let w = layout.width;
    let mut scratch = Vec::new();
    for row in buf.chunks_exact_mut(rb) {
        match layout.depth {
            1 | 8 => {
                for i in (1..row.len()).rev() {
                    row[i] = row[i].wrapping_sub(row[i - 1]);
                }
            }
            16 => {
                // One forward pass: the previous *original* sample stays in a
                // register, so nothing is re-read after being overwritten.
                let mut prev = 0u16;
                for s in row.as_chunks_mut::<2>().0 {
                    let cur = u16::from_be_bytes(*s);
                    *s = cur.wrapping_sub(prev).to_be_bytes();
                    prev = cur;
                }
            }
            32 => {
                scratch.resize(rb, 0);
                // Split into four byte planes (MSB first) and delta the whole
                // plane-major row. Plane k's first delta uses the last byte of
                // plane k - 1, so seed each plane's "previous" with it.
                let mut prev = [0u8; 4];
                if let Some(l) = row.as_chunks::<4>().0.last() {
                    prev = [0, l[0], l[1], l[2]];
                }
                let (p0, rest) = scratch.split_at_mut(w);
                let (p1, rest) = rest.split_at_mut(w);
                let (p2, p3) = rest.split_at_mut(w);
                let planes = p0.iter_mut().zip(p1.iter_mut()).zip(p2.iter_mut().zip(p3.iter_mut()));
                for (s, ((o0, o1), (o2, o3))) in row.as_chunks::<4>().0.iter().zip(planes) {
                    *o0 = s[0].wrapping_sub(prev[0]);
                    *o1 = s[1].wrapping_sub(prev[1]);
                    *o2 = s[2].wrapping_sub(prev[2]);
                    *o3 = s[3].wrapping_sub(prev[3]);
                    prev = [s[0], s[1], s[2], s[3]];
                }
                row.copy_from_slice(&scratch);
            }
            d => return Err(PsdError::Unsupported(format!("prediction for depth {d}"))),
        }
    }
    Ok(())
}

/// Reverses [`predict`] in place (decoder side).
pub fn unpredict(buf: &mut [u8], layout: &PlaneLayout) -> Result<()> {
    check_depth(layout.depth)?;
    let rb = layout.row_bytes();
    if rb == 0 {
        return Ok(());
    }
    let mut scratch = Vec::new();
    if layout.depth == 32 && buf.len() >= rb {
        scratch.try_reserve_exact(rb).map_err(|_| PsdError::OutOfMemory("not enough memory to undo the prediction"))?;
        scratch.resize(rb, 0);
    }
    unpredict_rows(buf, layout, &mut scratch)
}

/// Reverses prediction without allocating, using caller-accounted scratch memory.
///
/// `buf` must contain exactly `planes * height` complete rows. For 32-bit samples,
/// `scratch` must hold at least one row (`width * 4` bytes); other depths need none.
/// Layout, input length and scratch capacity are checked before any bytes are changed.
/// Scratch contents are overwritten. Unlike [`unpredict`], partial or surplus rows
/// are rejected, making this suitable for callers with explicit decode budgets.
pub fn unpredict_with_scratch(buf: &mut [u8], layout: &PlaneLayout, scratch: &mut [u8]) -> Result<()> {
    let rb = match layout.depth {
        1 => layout.width.div_ceil(8),
        8 => layout.width,
        16 => layout.width.checked_mul(2).ok_or(PsdError::LimitExceeded("row size overflow"))?,
        32 => layout.width.checked_mul(4).ok_or(PsdError::LimitExceeded("row size overflow"))?,
        d => return Err(PsdError::Unsupported(format!("prediction for depth {d}"))),
    };
    let expected =
        rb.checked_mul(layout.height).and_then(|n| n.checked_mul(layout.planes)).ok_or(PsdError::LimitExceeded("decoded size overflow"))?;
    if buf.len() != expected {
        return Err(PsdError::Invalid("prediction buffer length does not match layout".into()));
    }
    if rb == 0 || buf.is_empty() {
        return Ok(());
    }
    if layout.depth == 32 && scratch.len() < rb {
        return Err(PsdError::Invalid("prediction scratch is shorter than one row".into()));
    }
    unpredict_rows(buf, layout, scratch)
}

fn unpredict_rows(buf: &mut [u8], layout: &PlaneLayout, scratch: &mut [u8]) -> Result<()> {
    let rb = layout.row_bytes();
    let w = layout.width;
    for row in buf.chunks_exact_mut(rb) {
        match layout.depth {
            1 | 8 => {
                for i in 1..row.len() {
                    row[i] = row[i].wrapping_add(row[i - 1]);
                }
            }
            16 => {
                // Running sum carried in a register; one pass over the row.
                let mut acc = 0u16;
                for s in row.as_chunks_mut::<2>().0 {
                    acc = acc.wrapping_add(u16::from_be_bytes(*s));
                    *s = acc.to_be_bytes();
                }
            }
            32 => {
                scratch[..rb].copy_from_slice(row);
                let scratch = &scratch[..rb];
                // The byte-wise running sum runs across the four planes, so
                // plane k starts at the wrapping total of planes 0..k.
                let (p0, rest) = scratch.split_at(w);
                let (p1, rest) = rest.split_at(w);
                let (p2, p3) = rest.split_at(w);
                let sum = |p: &[u8]| p.iter().fold(0u8, |a, &b| a.wrapping_add(b));
                let b1 = sum(p0);
                let b2 = b1.wrapping_add(sum(p1));
                let b3 = b2.wrapping_add(sum(p2));
                let mut acc = [0u8, b1, b2, b3];
                let planes = p0.iter().zip(p1).zip(p2.iter().zip(p3));
                for (o, ((&s0, &s1), (&s2, &s3))) in row.as_chunks_mut::<4>().0.iter_mut().zip(planes) {
                    acc[0] = acc[0].wrapping_add(s0);
                    acc[1] = acc[1].wrapping_add(s1);
                    acc[2] = acc[2].wrapping_add(s2);
                    acc[3] = acc[3].wrapping_add(s3);
                    *o = acc;
                }
            }
            d => return Err(PsdError::Unsupported(format!("prediction for depth {d}"))),
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod parallel_rle_equivalence {
    use super::*;

    /// The parallel row packer's output must be byte-equal to a straightforward sequential
    /// encoding of the same plane, across depths, row counts around the chunking and data
    /// shapes (runs, noise, all-default).
    #[test]
    fn parallel_rle_matches_sequential() {
        let mut data: u64 = 0x9e37_79b9_7f4a_7c15;
        let mut next = move || {
            data ^= data << 13;
            data ^= data >> 7;
            data ^= data << 17;
            data
        };
        let layout_for = |rows: usize, rb: usize, version: Version| PlaneLayout { planes: 1, width: rb, height: rows, depth: 8, version };
        for (rows, rb, version) in [
            (0usize, 4usize, Version::Psd),
            (1, 4, Version::Psd),
            (7, 4, Version::Psb),
            (64, 4, Version::Psd),
            (65, 4, Version::Psb),  // chunk boundary
            (513, 4, Version::Psd), // more rows than threads on most runners
            (2049, 4, Version::Psb),
            (2, 4, Version::Psd), // fewer rows than threads
            (33, 3000, Version::Psd),
            (31, 20000, Version::Psb),
        ] {
            let pattern: Vec<u8> = match rows % 3 {
                0 => vec![7u8; rows * rb],                                   // long runs
                1 => (0..rows * rb).map(|i| (i * 31 % 251) as u8).collect(), // noise-ish
                _ => vec![0u8; rows * rb],                                   // all default
            };
            let pattern = if pattern.len() != rows * rb { vec![7u8; rows * rb] } else { pattern };
            let mut data = pattern.clone();
            if rows % 4 == 0 {
                // sprinkle runs into the noise
                for chunk in data.chunks_mut(97) {
                    if let Some(f) = chunk.first_mut() {
                        *f = 200;
                    }
                }
            }
            let _ = next();
            let layout = layout_for(rows, rb, version);
            let parallel = encode_rle(&data, &layout).expect("parallel encode");
            let sequential = encode_rle_sequential(&data, &layout).expect("sequential encode");
            assert_eq!(parallel, sequential, "rows {rows} rb {rb}");
            // photocraft#6607: measured first, then packed in place: one allocation, exactly the file's size.
            assert_eq!(parallel.capacity(), parallel.len(), "rows {rows} rb {rb}: the output grew or was over-allocated");
        }
    }

    /// A row too long for a PSD's 16-bit RLE count is the same error from the two-pass encoder.
    #[test]
    fn rle_rows_past_sixteen_bits_are_refused_in_psd() {
        let layout_for = |rows: usize, rb: usize, version: Version| PlaneLayout { planes: 1, width: rb, height: rows, depth: 8, version };
        let rb = 70_000;
        let layout = layout_for(3, rb, Version::Psd);
        let noise: Vec<u8> = (0..3 * rb).map(|i| (i * 31 % 251) as u8).collect();
        assert_eq!(encode_rle(&noise, &layout), Err(PsdError::LimitExceeded("RLE row exceeds 65535 bytes (use PSB)")));
        assert_eq!(encode_rle(&noise, &layout_for(3, rb, Version::Psb)), encode_rle_sequential(&noise, &layout_for(3, rb, Version::Psb)));
    }

    /// The pre-parallel encoder, kept as the oracle.
    fn encode_rle_sequential(decoded: &[u8], layout: &PlaneLayout) -> Result<Vec<u8>> {
        let rows = layout.rows()?;
        let rb = layout.row_bytes();
        let cs = layout.count_size();
        let mut out = vec![0u8; rows * cs];
        let mut enc = Vec::new();
        for row in 0..rows {
            let start = enc.len();
            packbits::encode(&decoded[row * rb..(row + 1) * rb], &mut enc);
            let n = enc.len() - start;
            if cs == 2 {
                let n = u16::try_from(n).map_err(|_| PsdError::LimitExceeded("RLE row exceeds 65535 bytes (use PSB)"))?;
                out[row * 2..row * 2 + 2].copy_from_slice(&n.to_be_bytes());
            } else {
                let n = u32::try_from(n).map_err(|_| PsdError::LimitExceeded("RLE row too large"))?;
                out[row * 4..row * 4 + 4].copy_from_slice(&n.to_be_bytes());
            }
        }
        out.extend_from_slice(&enc);
        Ok(out)
    }
}
