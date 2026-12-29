//! Strips and tiles compressed with Zstandard (Compression 50000, the code libtiff and GDAL write),
//! which the `tiff` crate reads only through a C library.
//!
//! The crate is shown a directory of uncompressed strips or tiles that lie after the end of the
//! file, and reads their bytes from [`Unpacked`]. So it applies the byte order and the predictors as
//! it does to any other image.

use std::error::Error;
use std::io::{self, ErrorKind};

use ruzstd::decoding::errors::FrameDecoderError;
use ruzstd::decoding::{BlockDecodingStrategy, FrameDecoder};

use super::{CodecError, File, Ifd, err, ifd};

/// The Compression value.
pub(super) const ZSTD: u64 = 50000;

/// The largest history a frame may ask for: what the strongest level of `zstd` uses, and the most
/// that `libzstd` takes unasked. A strip or tile is unpacked whole, so its own size is the bound.
const MAX_WINDOW: u64 = 128 << 20;

/// More than the decoder holds beside the history: its tables, and the literals, the sequences and the
/// stored bytes of a block, which the format bounds; and the block of up to 128 KiB that runs past the
/// size of a strip or tile before it is refused.
const WORKING_BYTES: u64 = 4 << 20;

const LONG8: u16 = 16;

/// The strips or tiles of a directory as they are after unpacking. In the view of the file that has
/// them, the end of the file is followed by a table of their offsets, one of their byte counts, and
/// their data, each `size` bytes.
pub(super) struct Unpacked {
    size: usize,
    /// Offset and byte count of each strip or tile in the file.
    chunks: Vec<(u64, u64)>,
    little_endian: bool,
    /// The bytes to see in the directory instead of its own.
    pub(super) patches: Vec<(u64, Vec<u8>)>,
}

/// The strip or tile a reader unpacked last.
#[derive(Default)]
pub(super) struct Current {
    chunk: Option<usize>,
    data: Vec<u8>,
}

impl Unpacked {
    /// The strips or tiles of `dir` (their tables are the tags `offsets_tag` and `counts_tag`), each
    /// `size` bytes when unpacked. `None` for any other compression.
    pub(super) fn of(
        f: &File<'_>,
        dir: &Ifd,
        (offsets_tag, counts_tag): (u16, u16),
        size: impl FnOnce() -> Option<usize>,
    ) -> Result<Option<Self>, CodecError> {
        if f.tag_uint(dir, ifd::TAG_COMPRESSION) != Some(ZSTD) {
            return Ok(None);
        }
        let size = size().ok_or_else(|| CodecError::LimitExceeded("strip or tile size".into()))?;
        let (offsets, sizes) = dir.get(offsets_tag).zip(dir.get(counts_tag)).ok_or_else(|| err("missing strip or tile tables"))?;
        let mut chunks = Vec::new();
        chunks
            .try_reserve_exact(usize::try_from(offsets.count).unwrap_or(usize::MAX))
            .map_err(|_| CodecError::LimitExceeded("strip or tile table".into()))?;
        chunks.extend((0..offsets.count).map(|i| (f.uint(offsets, i).unwrap_or(u64::MAX), f.uint(sizes, i).unwrap_or(0))));
        let mut unpacked = Self { size, chunks, little_endian: f.le, patches: Vec::new() };
        unpacked.patches = unpacked.point(f, dir, (offsets_tag, counts_tag)).ok_or_else(|| err("malformed Zstandard strip or tile tables"))?;
        Ok(Some(unpacked))
    }

    /// Bytes of one strip or tile.
    pub(super) fn size(&self) -> usize {
        self.size
    }

    /// A bound on the memory that unpacking one strip or tile takes: its bytes, once in the decoder's
    /// history (which grows by doubling) and once out of it, and the decoder's own buffers.
    pub(super) fn working_bytes(&self) -> u64 {
        (self.size as u64).saturating_mul(3).saturating_add(WORKING_BYTES)
    }

    /// Bytes of one of the two tables.
    fn table_len(&self) -> u64 {
        (self.chunks.len() as u64).saturating_mul(8)
    }

    /// Entry `i` of the two tables, taken as one.
    fn table_value(&self, i: u64, file_len: u64) -> u64 {
        let count = self.chunks.len() as u64;
        if i >= count {
            return self.size as u64;
        }
        file_len.saturating_add(self.table_len().saturating_mul(2)).saturating_add(i.saturating_mul(self.size as u64))
    }

    /// The directory's Compression as "none", and its offsets and byte counts as the tables here.
    fn point(&self, f: &File<'_>, dir: &Ifd, (offsets_tag, counts_tag): (u16, u16)) -> Option<Vec<(u64, Vec<u8>)>> {
        let file_len = f.b.len() as u64;
        // Every offset past the file, up to the end of the last strip or tile, can be told apart.
        let data = (self.chunks.len() as u64).checked_mul(self.size as u64)?;
        file_len.checked_add(self.table_len().checked_mul(2)?)?.checked_add(data)?;
        let bytes = |v: u64| if self.little_endian { v.to_le_bytes() } else { v.to_be_bytes() };
        let short = |v: u16| if self.little_endian { v.to_le_bytes() } else { v.to_be_bytes() }.to_vec();
        let (first, entry, field) = if f.big { (8, 20, 12) } else { (2, 12, 8) };
        let mut patches = Vec::new();
        for i in 0..f.entry_count(dir.at)? {
            let at = dir.at.checked_add(first)?.checked_add(i.checked_mul(entry)?)?;
            let table = match f.u16_at(at)? {
                ifd::TAG_COMPRESSION => {
                    let v = dir.get(ifd::TAG_COMPRESSION).filter(|e| e.count == 1 && matches!(e.ty, 3 | 4))?;
                    let v16 = if self.little_endian || v.ty == 3 { v.value_at } else { v.value_at.checked_add(2)? };
                    patches.push((v16, short(1)));
                    continue;
                }
                tag if tag == offsets_tag => 0,
                tag if tag == counts_tag => self.table_len(),
                _ => continue,
            };
            let value = match (f.big, self.chunks.len()) {
                // One 8-byte value stands in a BigTIFF entry itself.
                (true, 1) => bytes(self.table_value(table / 8, file_len)).to_vec(),
                (true, _) => bytes(file_len.checked_add(table)?).to_vec(),
                (false, _) => {
                    let at = u32::try_from(file_len.checked_add(table)?).ok()?;
                    if self.little_endian { at.to_le_bytes() } else { at.to_be_bytes() }.to_vec()
                }
            };
            patches.push((at.checked_add(2)?, short(LONG8)));
            patches.push((at.checked_add(field)?, value));
        }
        Some(patches)
    }

    /// Reads from `pos` bytes after the end of the file `b`.
    pub(super) fn read(&self, b: &[u8], pos: u64, out: &mut [u8], current: &mut Current) -> io::Result<usize> {
        let tables = self.table_len().saturating_mul(2);
        let Some(pos) = pos.checked_sub(tables) else {
            let value = self.table_value(pos / 8, b.len() as u64);
            let value = if self.little_endian { value.to_le_bytes() } else { value.to_be_bytes() };
            return Ok(copy(value.get((pos % 8) as usize..), out));
        };
        let size = (self.size as u64).max(1);
        let (Ok(chunk), Ok(at)) = (usize::try_from(pos / size), usize::try_from(pos % size)) else { return Ok(0) };
        if current.chunk != Some(chunk) {
            let Some(&place) = self.chunks.get(chunk) else { return Ok(0) };
            current.chunk = None;
            current.data = Vec::new();
            current.data = self.unpack(b, place)?;
            current.chunk = Some(chunk);
        }
        match copy(current.data.get(at..), out) {
            0 if !out.is_empty() => Err(ErrorKind::UnexpectedEof.into()),
            n => Ok(n),
        }
    }

    /// The bytes of the strip or tile stored at `at`, `len` bytes long.
    fn unpack(&self, b: &[u8], (at, len): (u64, u64)) -> io::Result<Vec<u8>> {
        let end = at.checked_add(len).and_then(|end| usize::try_from(end).ok());
        let mut stored = usize::try_from(at).ok().zip(end).and_then(|(at, end)| b.get(at..end)).ok_or(ErrorKind::UnexpectedEof)?;
        let damaged = |e: &dyn std::fmt::Display| io::Error::new(ErrorKind::InvalidData, format!("Zstandard data: {e}"));
        // Data that ends too early is reported as such, so that the other strips and tiles are kept.
        let failed = |e: FrameDecoderError| {
            let mut cause: Option<&(dyn Error + 'static)> = Some(&e);
            while let Some(c) = cause {
                if c.downcast_ref::<io::Error>().is_some_and(|c| c.kind() == ErrorKind::UnexpectedEof) {
                    return ErrorKind::UnexpectedEof.into();
                }
                cause = c.source();
            }
            damaged(&e)
        };
        let mut frame = FrameDecoder::new();
        frame.set_max_window_size(MAX_WINDOW);
        frame.reset(&mut stored).map_err(failed)?;
        // Past the size by one: a frame that ends there may close with an empty block.
        let enough = BlockDecodingStrategy::UptoBytes(self.size.saturating_add(1));
        // The last block of a frame is not held to that size.
        if !frame.decode_blocks(&mut stored, enough).map_err(failed)? || frame.can_collect() > self.size {
            return Err(damaged(&"longer than its strip or tile"));
        }
        Ok(frame.collect().unwrap_or_default())
    }
}

/// Copies what fits of `from` into `out`.
fn copy(from: Option<&[u8]>, out: &mut [u8]) -> usize {
    let from = from.unwrap_or_default();
    for (to, from) in out.iter_mut().zip(from) {
        *to = *from;
    }
    from.len().min(out.len())
}
