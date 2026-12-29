//! Strips and tiles in CCITT Group 3 fax code, which the `tiff` crate does not decode: Compression 2
//! (TIFF 6.0 section 10, rows of T.4 run lengths, each starting on a byte) and 3 (section 11, T.4
//! with its end-of-line codes).

use std::io::{Read, Seek, SeekFrom};

use craft_stream_codecs::{CcittParams, decode_ccitt_within};

use super::bands::Tally;
use super::{CodecError, File, Ifd, err, ifd};

const TAG_T4_OPTIONS: u16 = 292;

/// Whether Compression `code` is Group 3, which [`Fax`] decodes.
pub(super) fn is_group3(code: u64) -> bool {
    matches!(code, 2 | 3)
}

/// How a directory's strips or tiles are coded, and where they are.
pub(super) struct Fax {
    params: CcittParams,
    /// The offset and byte count of each strip or tile.
    chunks: Vec<(u64, u64)>,
    /// The most coded bytes to read for one strip or tile.
    max_coded: usize,
}

impl Fax {
    /// The Group 3 data of `dir`, `columns` pixels a strip or tile; `None` for any other compression.
    /// Coded data longer than `max_coded` bytes a strip or tile is refused when it is read.
    pub(super) fn of(
        f: &File<'_>,
        dir: &Ifd,
        columns: usize,
        (offsets, sizes): (&ifd::Entry, &ifd::Entry),
        max_coded: usize,
    ) -> Result<Option<Fax>, CodecError> {
        let compression = f.tag_uint(dir, ifd::TAG_COMPRESSION).unwrap_or(1);
        if !is_group3(compression) {
            return Ok(None);
        }
        let row_per_byte = compression == 2;
        let two_dimensional = !row_per_byte && f.tag_uint(dir, TAG_T4_OPTIONS).is_some_and(|options| options & 1 != 0);
        let params = CcittParams {
            k: i64::from(two_dimensional),
            columns: i64::try_from(columns).map_err(|_| err("fax rows too wide"))?,
            encoded_byte_align: row_per_byte,
            end_of_block: !row_per_byte,
            black_is_1: true,
            ..Default::default()
        };
        let mut chunks = Vec::new();
        let count = usize::try_from(offsets.count).unwrap_or(usize::MAX);
        chunks.try_reserve_exact(count).map_err(|_| CodecError::LimitExceeded("strip or tile table".into()))?;
        chunks.extend((0..offsets.count).map(|i| (f.uint(offsets, i).unwrap_or(0), f.uint(sizes, i).unwrap_or(0))));
        Ok(Some(Fax { params, chunks, max_coded }))
    }

    /// Decodes strip or tile `chunk` into the packed rows of `out`, `stride` bytes each. Rows the data
    /// does not hold, or that come after damage in it, are left blank and counted as missing.
    pub(super) fn read_chunk(&self, file: &mut (impl Read + Seek), chunk: u32, stride: usize, out: &mut [u8]) -> Result<Tally, CodecError> {
        out.fill(0);
        let &(at, len) = usize::try_from(chunk).ok().and_then(|i| self.chunks.get(i)).ok_or_else(|| err("chunk index out of range"))?;
        file.seek(SeekFrom::Start(at)).map_err(err)?;
        let mut coded = Vec::new();
        // One byte past the limit tells data that ends there from data that goes on.
        file.take(len.min((self.max_coded as u64).saturating_add(1))).read_to_end(&mut coded).map_err(err)?;
        if coded.len() > self.max_coded {
            return Err(CodecError::LimitExceeded("the fax data of a strip or tile".into()));
        }
        let wanted = out.chunks_exact(stride.max(1)).len();
        let rows = u32::try_from(wanted).map_err(|_| err("too many fax rows"))?;
        // The rows are bounded by `out`, which the image's limits already allow.
        let mut work = u64::MAX;
        let decoded = decode_ccitt_within(&coded, &self.params, rows, &mut work).map_err(err)?;
        let coded_stride = usize::try_from(self.params.columns).unwrap_or(0).div_ceil(8).max(1);
        let mut found = 0;
        for (row, coded) in out.chunks_exact_mut(stride.max(1)).zip(decoded.chunks_exact(coded_stride)) {
            for (pixels, coded) in row.iter_mut().zip(coded) {
                *pixels = *coded;
            }
            found += 1;
        }
        Ok(Tally { decoded: usize::from(found > 0), missing: usize::from(found < wanted) })
    }
}
