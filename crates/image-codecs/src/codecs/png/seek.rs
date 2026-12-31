//! Rows of a PNG from any row on: [`PngSeekRows`] continues from states of the decompressor that an
//! earlier read of the file saved in [`PngRestarts`].

use std::collections::BTreeMap;
use std::sync::Arc;

use miniz_oxide::inflate::TINFLStatus;
use miniz_oxide::inflate::core::{DecompressorOxide, decompress, inflate_flags};

use super::{PngDecodeRows, PngHeader, SampleType, SharedInput, err, to_native_endian};
use crate::error::CodecError;

/// An image has at most one saved place for this many decompressed bytes.
const BYTES_PER_PLACE: u64 = if cfg!(test) { 1 << 10 } else { 2 << 20 };

/// Places in the image data of a PNG where [`PngDecodeRows::seek_rows`] can start to read, saved by
/// the reads made so far. They are spread evenly over the image, and all of them together take about
/// the bytes given to [`PngRestarts::new`] at most. Cloning shares the places.
#[derive(Clone)]
pub struct PngRestarts {
    max_bytes: usize,
    file: Option<FileMark>,
    /// By the row that is read next from each place.
    places: BTreeMap<u32, Arc<Place>>,
}

/// What tells one file from another.
#[derive(Clone, Copy, PartialEq, Eq)]
struct FileMark {
    len: usize,
    header: PngHeader,
    /// Where the data of the first IDAT chunk starts.
    data: usize,
    /// The checksum of all before that and of [`SAMPLES`] pieces of the rest.
    sum: u32,
}

/// How many pieces of [`SAMPLE`] bytes, spread over a file, [`FileMark`] tells it from others by.
const SAMPLES: usize = 64;
const SAMPLE: usize = 64;

impl FileMark {
    fn of(bytes: &[u8], header: PngHeader, data: usize) -> Self {
        let mut crc = crc32fast::Hasher::new();
        let (head, rest) = bytes.split_at_checked(data).unwrap_or((bytes, &[]));
        crc.update(head);
        for piece in rest.chunks(rest.len().div_ceil(SAMPLES).max(SAMPLE)) {
            crc.update(piece.get(..SAMPLE).unwrap_or(piece));
        }
        Self { len: bytes.len(), header, data, sum: crc.finalize() }
    }
}

impl PngRestarts {
    /// No places yet. Reads save at most `max_bytes` bytes of them. A file so small that reading it from
    /// the top takes little time gets none.
    pub fn new(max_bytes: usize) -> Self {
        Self { max_bytes, file: None, places: BTreeMap::new() }
    }

    /// The bytes that the saved places take, but for a few that the map of them takes.
    pub fn bytes(&self) -> usize {
        self.places.values().map(|place| Place::bytes(place.previous.len())).sum()
    }

    /// The rows that reading can start at without reading the rows above them, besides the first.
    pub fn rows(&self) -> impl Iterator<Item = u32> + '_ {
        self.places.keys().copied()
    }

    /// Add the places another read of the same file saved. Those saved within another limit, or of a file
    /// that [`PngDecodeRows::seek_rows`] tells from this one, are left out.
    pub fn merge(&mut self, other: Self) {
        if self.max_bytes != other.max_bytes {
            return;
        }
        if self.file.is_none() {
            *self = other;
        } else if self.file == other.file {
            // Both have the places of one grid of rows, so the sum of them is within the limit.
            self.places.extend(other.places);
        }
    }
}

/// The state of the decompressor before a row.
#[derive(Clone)]
struct Place {
    /// The next byte of image data in the file, and the end of the IDAT chunk it is in.
    at: usize,
    end: usize,
    /// The checksum of that chunk up to `at`.
    crc: crc32fast::Hasher,
    inflate: Inflater,
    /// The samples of the row above as the file stores them, which the row's filter refers to.
    previous: Vec<u8>,
}

impl Place {
    /// The bytes that a place in an image of `stride` stored bytes a row takes.
    fn bytes(stride: usize) -> usize {
        // The B-tree's entry and the counts of the `Arc`.
        const ENTRY: usize = 64;
        size_of::<Self>() + size_of::<DecompressorOxide>() + 2 * HISTORY + ENTRY + stride
    }

    /// Go on to the next IDAT chunk of `bytes`, once this one's checksum is right. False when there is none.
    fn next_chunk(&mut self, bytes: &[u8]) -> Result<bool, CodecError> {
        let next = self.end.checked_add(4).ok_or_else(ended)?;
        let stored = bytes.get(self.end..next).and_then(|crc| crc.first_chunk::<4>()).ok_or_else(ended)?;
        if self.crc.clone().finalize() != u32::from_be_bytes(*stored) {
            return Err(err("the checksum of an IDAT chunk is wrong"));
        }
        let (kind, data) = chunk_at(bytes, next).ok_or_else(ended)?;
        if &kind != b"IDAT" {
            return Ok(false);
        }
        self.crc = crc32fast::Hasher::new();
        self.crc.update(&kind);
        (self.at, self.end) = (data.start, data.end);
        Ok(true)
    }

    /// Check that the compressed data has its end, once the last row of the image is read, and the checksums of the
    /// rest of the image data. Data that decompresses to far more than the rows is not followed to its end.
    fn finish(&mut self, bytes: &[u8]) -> Result<(), CodecError> {
        let (mut surplus, mut past) = ([0; 512], 0);
        while !self.inflate.done && past <= HISTORY {
            let input = bytes.get(self.at..self.end.min(bytes.len())).ok_or_else(ended)?;
            let (taken, given) = self.inflate.read(input, &mut surplus)?;
            self.crc.update(input.get(..taken).unwrap_or_default());
            self.at += taken;
            past += given;
            if (taken, given) == (0, 0) && !self.inflate.done && !self.next_chunk(bytes)? {
                return Err(err("the compressed image data has no end"));
            }
        }
        loop {
            self.crc.update(bytes.get(self.at..self.end).ok_or_else(ended)?);
            self.at = self.end;
            if !self.next_chunk(bytes)? {
                return Ok(());
            }
        }
    }

    /// Fill `out` with the next bytes of the decompressed image data of the file `bytes`.
    fn read(&mut self, bytes: &[u8], out: &mut [u8]) -> Result<(), CodecError> {
        let mut filled = 0;
        while let Some(rest) = out.get_mut(filled..).filter(|rest| !rest.is_empty()) {
            let input = bytes.get(self.at..self.end.min(bytes.len())).ok_or_else(ended)?;
            let (taken, given) = self.inflate.read(input, rest)?;
            self.crc.update(input.get(..taken).unwrap_or_default());
            self.at += taken;
            filled += given;
            if (taken, given) == (0, 0) && (self.inflate.done || !self.next_chunk(bytes)?) {
                return Err(ended());
            }
        }
        Ok(())
    }
}

/// How far back deflate data refers at most.
const HISTORY: usize = 32 << 10;

/// Decompresses zlib data piece by piece. A reference to before the start of the data is an error.
#[derive(Clone)]
struct Inflater {
    core: Box<DecompressorOxide>,
    /// The bytes decompressed last, twice [`HISTORY`] of them at most.
    window: Vec<u8>,
    /// How much of `window` is given out, and how much is filled.
    given: usize,
    made: usize,
    done: bool,
}

impl Inflater {
    fn new() -> Self {
        Self { core: Box::default(), window: vec![0; 2 * HISTORY], given: 0, made: 0, done: false }
    }

    /// Fill the start of `out` from `input`: the bytes taken and given, none of either when all of `input`
    /// is taken or the data has ended.
    fn read(&mut self, input: &[u8], out: &mut [u8]) -> Result<(usize, usize), CodecError> {
        let mut taken = 0;
        if self.given == self.made && !self.done {
            if self.made == self.window.len() {
                self.window.copy_within(HISTORY.., 0);
                (self.given, self.made) = (HISTORY, HISTORY);
            }
            let flags = inflate_flags::TINFL_FLAG_PARSE_ZLIB_HEADER
                | inflate_flags::TINFL_FLAG_HAS_MORE_INPUT
                | inflate_flags::TINFL_FLAG_USING_NON_WRAPPING_OUTPUT_BUF
                | inflate_flags::TINFL_FLAG_IGNORE_ADLER32;
            let (status, read, written) = decompress(&mut self.core, input, &mut self.window, self.made, flags);
            taken = read;
            self.made += written;
            match status {
                TINFLStatus::Done => self.done = true,
                TINFLStatus::NeedsMoreInput | TINFLStatus::HasMoreOutput => {}
                _ => return Err(err(format!("corrupt deflate stream: {status:?}"))),
            }
        }
        let ready = self.window.get(self.given..self.made).unwrap_or_default();
        let given = ready.len().min(out.len());
        if let (Some(out), Some(ready)) = (out.get_mut(..given), ready.get(..given)) {
            out.copy_from_slice(ready);
        }
        self.given += given;
        Ok((taken, given))
    }
}

/// A row of `len` zero bytes.
fn blank(len: usize) -> Result<Vec<u8>, CodecError> {
    let mut row = Vec::new();
    row.try_reserve_exact(len).map_err(|_| CodecError::LimitExceeded(format!("cannot allocate {len} bytes for a row")))?;
    row.resize(len, 0);
    Ok(row)
}

fn ended() -> CodecError {
    err("the image data ends before the last row")
}

/// The kind of the chunk at `at` of the file `bytes`, and where its data is.
fn chunk_at(bytes: &[u8], at: usize) -> Option<([u8; 4], std::ops::Range<usize>)> {
    let head = bytes.get(at..at.checked_add(8)?)?;
    let (len, kind) = head.split_first_chunk::<4>()?;
    let start = at + 8;
    Some((*kind.first_chunk()?, start..start.checked_add(u32::from_be_bytes(*len) as usize)?))
}

/// Reads the rows of a PNG one at a time from a chosen row on ([`PngDecodeRows::seek_rows`]), with the
/// samples that [`PngDecodeRows::step_stream`] gives. Up to 64 KiB of image data past the row asked for is
/// decompressed with it, so damage there can fail it. The checksums of all image data are checked with the
/// last row. The chunks after the image data are not read.
pub struct PngSeekRows<B: AsRef<[u8]>> {
    bytes: SharedInput<B>,
    header: PngHeader,
    /// Where the row after `current` is read from. Its `previous` holds the row before that one.
    place: Place,
    row: u32,
    /// The filter type and the stored samples of a row.
    current: Vec<u8>,
    /// The bytes from a stored sample to the one its filter refers to on the left.
    pixel: usize,
    expand: Expand,
    /// The row given out.
    out: Vec<u8>,
    /// Save a place before each row that is a multiple of this.
    save: Option<u32>,
    restarts: PngRestarts,
}

impl<B: AsRef<[u8]>> PngDecodeRows<B> {
    /// A reader of the rows from the last place of `restarts` at or above `row` on, or from the first row
    /// when there is none. [`PngSeekRows::row`] tells where it is: rows above the wanted one are passed
    /// with [`PngSeekRows::skip_row`]. It saves places as it reads, which
    /// [`PngSeekRows::restarts`] gives. Rows already read from `self` don't matter.
    ///
    /// Only for a file that is [`streamable`](PngDecodeRows::streamable) before its rows are read.
    /// `restarts` has to be of this file: places of another one are dropped when its length, a chunk before
    /// its image data or one of a few pieces of its image data differs, but the files aren't compared whole.
    pub fn seek_rows(&self, row: u32, restarts: &PngRestarts) -> Result<PngSeekRows<B>, CodecError> {
        if !self.in_order {
            return Err(err("this PNG requires whole-image decoding"));
        }
        let header = self.header();
        if row >= header.height {
            return Err(err("the row is past the end of the image"));
        }
        let info = self.reader.info();
        let bits = info.color_type.samples() * info.bit_depth as usize;
        // At most 64 bits a pixel, and a row in bytes may fit `usize` where one in bits doesn't.
        let stride = usize::try_from((u64::from(header.width) * bits as u64).div_ceil(8)).map_err(|_| err("image too large"))?;
        let bytes = self.bytes.as_ref();
        let (kind, data) = image_data(bytes).ok_or_else(ended)?;
        let mark = FileMark::of(bytes, header, data.start);
        let mut restarts = restarts.clone();
        if restarts.file != Some(mark) {
            restarts.places.clear();
            restarts.file = Some(mark);
        }
        let (row, place) = if let Some((row, place)) = restarts.places.range(..=row).next_back() {
            (*row, Place::clone(place))
        } else {
            let mut crc = crc32fast::Hasher::new();
            crc.update(&kind);
            (0, Place { at: data.start, end: data.end, crc, inflate: Inflater::new(), previous: blank(stride)? })
        };
        Ok(PngSeekRows {
            bytes: self.bytes.clone(),
            header,
            place,
            row,
            current: blank(stride.saturating_add(1))?,
            pixel: bits.div_ceil(8),
            expand: Expand::of(info, header.layout.channels())?,
            out: blank(self.line)?,
            save: spacing(restarts.max_bytes, stride, header.height),
            restarts,
        })
    }
}

/// The rows between two saved places of an image of `height` rows of `stride` stored bytes, for all of
/// them to take at most `max_bytes` and to be [`BYTES_PER_PLACE`] decompressed bytes apart at least. `None`
/// when none are saved.
fn spacing(max_bytes: usize, stride: usize, height: u32) -> Option<u32> {
    let line = stride as u64 + 1;
    let useful = line.saturating_mul(u64::from(height)) / BYTES_PER_PLACE;
    let places = useful.min((max_bytes / Place::bytes(stride)) as u64).min(u64::from(height));
    // At most `height`, since the image has the bytes of one place at least.
    let nearest = BYTES_PER_PLACE.div_ceil(line) as u32;
    (places > 0).then(|| height.div_ceil(places as u32 + 1).max(nearest))
}

/// The kind and the data of the first IDAT chunk of the PNG `bytes`.
fn image_data(bytes: &[u8]) -> Option<([u8; 4], std::ops::Range<usize>)> {
    let mut at = 8;
    loop {
        let (kind, data) = chunk_at(bytes, at)?;
        if &kind == b"IDAT" {
            return Some((kind, data));
        }
        at = data.end.checked_add(4)?;
    }
}

impl<B: AsRef<[u8]>> PngSeekRows<B> {
    /// The row read next, the height of the image after the last one and after an error. No more rows can be
    /// read then.
    pub fn row(&self) -> u32 {
        self.row
    }

    /// The size and pixel format of the rows.
    pub fn header(&self) -> PngHeader {
        self.header
    }

    /// Pass over the next row. Its samples are decompressed but not converted.
    pub fn skip_row(&mut self) -> Result<(), CodecError> {
        self.advance()
    }

    /// The samples of the next row, native-endian.
    pub fn read_row(&mut self) -> Result<&[u8], CodecError> {
        self.advance()?;
        self.expand.expand(&self.place.previous, &mut self.out);
        if self.header.sample == SampleType::U16 {
            to_native_endian(&mut self.out);
        }
        Ok(&self.out)
    }

    /// The same reader, saving no places.
    pub fn without_saving(self) -> Self {
        Self { save: None, ..self }
    }

    /// The places this read began with and the ones it saved so far, also after an error.
    pub fn restarts(&self) -> &PngRestarts {
        &self.restarts
    }

    /// Read the next row into [`Place::previous`]. After an error the reader gives no more rows.
    fn advance(&mut self) -> Result<(), CodecError> {
        if self.row >= self.header.height {
            return Err(err("the image has no more rows"));
        }
        let row = std::mem::replace(&mut self.row, self.header.height);
        if self.save.is_some_and(|step| row > 0 && row.is_multiple_of(step)) {
            self.restarts.places.entry(row).or_insert_with(|| Arc::new(self.place.clone()));
        }
        self.place.read(self.bytes.as_ref(), &mut self.current)?;
        let (filter, samples) = self.current.split_first_mut().ok_or_else(ended)?;
        unfilter(*filter, self.pixel, &self.place.previous, samples)?;
        self.place.previous.copy_from_slice(samples);
        if row + 1 == self.header.height {
            self.place.finish(self.bytes.as_ref())?;
        }
        self.row = row + 1;
        Ok(())
    }
}

/// Undo filter type `filter` of the row `current` below the row `above`, of pixels of `pixel` bytes.
fn unfilter(filter: u8, pixel: usize, above: &[u8], current: &mut [u8]) -> Result<(), CodecError> {
    match (filter, pixel) {
        (0, _) => {}
        (2, _) => current.iter_mut().zip(above).for_each(|(x, b)| *x = x.wrapping_add(*b)),
        (1 | 3 | 4, 1) => unfilter_left::<1>(filter, above, current),
        (1 | 3 | 4, 2) => unfilter_left::<2>(filter, above, current),
        (1 | 3 | 4, 3) => unfilter_left::<3>(filter, above, current),
        (1 | 3 | 4, 4) => unfilter_left::<4>(filter, above, current),
        (1 | 3 | 4, 6) => unfilter_left::<6>(filter, above, current),
        (1 | 3 | 4, 8) => unfilter_left::<8>(filter, above, current),
        _ => return Err(err(format!("unknown filter type {filter}"))),
    }
    Ok(())
}

/// The filter types that refer to the pixel on the left: Sub (1), Average (3) and Paeth (4).
fn unfilter_left<const N: usize>(filter: u8, above: &[u8], current: &mut [u8]) {
    let rows = current.as_chunks_mut::<N>().0.iter_mut().zip(above.as_chunks::<N>().0);
    let mut left = [0u8; N];
    match filter {
        1 => {
            for (x, _) in rows {
                left = std::array::from_fn(|i| x[i].wrapping_add(left[i]));
                *x = left;
            }
        }
        3 => {
            for (x, b) in rows {
                left = std::array::from_fn(|i| x[i].wrapping_add(left[i].midpoint(b[i])));
                *x = left;
            }
        }
        _ => {
            let mut corner = [0u8; N];
            for (x, b) in rows {
                left = std::array::from_fn(|i| x[i].wrapping_add(paeth(left[i], b[i], corner[i])));
                *x = left;
                corner = *b;
            }
        }
    }
}

/// The PNG specification's Paeth predictor: of left, above and above left, the one nearest to
/// `a + b - c`.
fn paeth(a: u8, b: u8, c: u8) -> u8 {
    let (wa, wb, wc) = (i16::from(a), i16::from(b), i16::from(c));
    let (pa, pb, pc) = ((wb - wc).abs(), (wa - wc).abs(), (wa + wb - 2 * wc).abs());
    let nearest = if pb <= pc { b } else { c };
    if pa <= pb && pa <= pc { a } else { nearest }
}

/// How the stored samples of a row become the ones [`PngDecodeRows`] gives out.
enum Expand {
    /// They are the same.
    Copy,
    /// Gray or RGB pixels of `size` bytes, `sample` bytes a channel, of which `clear` is transparent.
    Key { size: usize, sample: usize, clear: Vec<u8> },
    /// Samples of `bits` bits with the pixel for each value, of which the first `channels` bytes are
    /// given out.
    Table { bits: usize, channels: usize, colors: Box<[[u8; 4]; 256]> },
}

impl Expand {
    fn of(info: &png::Info<'_>, channels: usize) -> Result<Self, CodecError> {
        let bits = info.bit_depth as usize;
        // A `tRNS` after the image data, which `info` has once all rows are read, gives the rows no alpha.
        let key = info.trns.as_deref().filter(|_| matches!(channels, 2 | 4));
        Ok(match info.color_type {
            png::ColorType::Indexed => {
                let palette = info.palette.as_deref().ok_or_else(|| err("the palette is missing"))?.as_chunks::<3>().0;
                // More alpha values than colors are no alpha values.
                let alpha = key.filter(|alpha| alpha.len() <= palette.len()).unwrap_or_default();
                let mut colors = Box::new([[0, 0, 0, 255]; 256]);
                for (at, (color, [r, g, b])) in colors.iter_mut().zip(palette).enumerate() {
                    *color = [*r, *g, *b, alpha.get(at).copied().unwrap_or(255)];
                }
                Self::Table { bits, channels, colors }
            }
            png::ColorType::Grayscale if bits < 8 => {
                let mut colors = Box::new([[0; 4]; 256]);
                let clear = key.and_then(|key| key.first()).copied();
                let scale = 255 / ((1u16 << bits) - 1);
                for (value, color) in (0u8..1 << bits).zip(colors.iter_mut()) {
                    let gray = (u16::from(value) * scale) as u8;
                    *color = [gray, if Some(value) == clear { 0 } else { 255 }, 0, 0];
                }
                Self::Table { bits, channels, colors }
            }
            png::ColorType::Grayscale | png::ColorType::Rgb => match key {
                Some(key) => Self::Key { size: info.color_type.samples() * bits / 8, sample: bits / 8, clear: key.to_vec() },
                None => Self::Copy,
            },
            png::ColorType::GrayscaleAlpha | png::ColorType::Rgba => Self::Copy,
        })
    }

    /// Fill `out` with the samples given out for the stored samples `row`.
    fn expand(&self, row: &[u8], out: &mut [u8]) {
        match self {
            Self::Copy => out.copy_from_slice(row),
            Self::Key { size, sample, clear } => {
                for (pixel, out) in row.chunks_exact(*size).zip(out.chunks_exact_mut(size + sample)) {
                    let (color, alpha) = out.split_at_mut(*size);
                    color.copy_from_slice(pixel);
                    alpha.fill(if pixel == clear { 0 } else { 255 });
                }
            }
            Self::Table { bits: 8, channels, colors } => {
                for (value, out) in row.iter().zip(out.chunks_exact_mut(*channels)) {
                    out.copy_from_slice(colors[usize::from(*value)].get(..*channels).unwrap_or_default());
                }
            }
            Self::Table { bits, channels, colors } => {
                let (mask, count) = ((1u8 << bits) - 1, 8 / bits);
                for (packed, out) in row.iter().zip(out.chunks_mut(channels * count)) {
                    for (at, out) in out.chunks_exact_mut(*channels).enumerate() {
                        let value = (packed >> (8 - bits * (at + 1))) & mask;
                        out.copy_from_slice(colors[usize::from(value)].get(..*channels).unwrap_or_default());
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::options::Limits;

    const WIDTH: u32 = 61;
    const HEIGHT: u32 = 400;
    const ROOM: usize = 1 << 20;

    /// How the samples of a test image are stored.
    struct Stored {
        color: png::ColorType,
        depth: png::BitDepth,
        palette: Option<Vec<u8>>,
        key: Option<Vec<u8>>,
    }

    impl Stored {
        fn new(color: png::ColorType, depth: png::BitDepth) -> Self {
            Self { color, depth, palette: None, key: None }
        }

        fn key(self, key: &[u8]) -> Self {
            Self { key: Some(key.to_vec()), ..self }
        }

        /// With a palette of `colors` colors.
        fn palette(self, colors: u8) -> Self {
            Self { palette: Some((0..colors).flat_map(|c| [c, c.wrapping_mul(7), 255 - c]).collect()), ..self }
        }

        /// A PNG of [`WIDTH`] by [`HEIGHT`] pixels, its image data in chunks of 700 bytes.
        fn png(&self, filter: png::Filter) -> Vec<u8> {
            let mut out = Vec::new();
            let mut encoder = png::Encoder::new(&mut out, WIDTH, HEIGHT);
            encoder.set_color(self.color);
            encoder.set_depth(self.depth);
            encoder.set_filter(filter);
            if let Some(palette) = &self.palette {
                encoder.set_palette(palette.clone());
            }
            if let Some(key) = &self.key {
                encoder.set_trns(key.clone());
            }
            let stride = (WIDTH as usize * self.color.samples() * self.depth as usize).div_ceil(8);
            // Few values, so that some pixels are the transparent one and matches reach far back.
            let data: Vec<u8> = (0..stride * HEIGHT as usize).map(|i| ((i.wrapping_mul(2_654_435_761) >> 13) % 5) as u8 * 17).collect();
            let mut writer = encoder.write_header().unwrap();
            writer.write_image_data(&data).unwrap();
            writer.finish().unwrap();
            rechunked(&out, 700)
        }
    }

    fn put_chunk(out: &mut Vec<u8>, kind: &[u8], data: &[u8]) {
        out.extend((data.len() as u32).to_be_bytes());
        let at = out.len();
        out.extend(kind);
        out.extend(data);
        let crc = crc32fast::hash(&out[at..]);
        out.extend(crc.to_be_bytes());
    }

    /// The PNG `bytes` with its image data in chunks of `size` bytes, an empty one among them.
    fn rechunked(bytes: &[u8], size: usize) -> Vec<u8> {
        let (mut out, mut idat, mut at) = (bytes[..8].to_vec(), Vec::new(), 8);
        while let Some((kind, data)) = chunk_at(bytes, at) {
            at = data.end + 4;
            match &kind {
                b"IDAT" => idat.extend_from_slice(&bytes[data]),
                b"IEND" => {
                    for (i, part) in idat.chunks(size).enumerate() {
                        put_chunk(&mut out, b"IDAT", part);
                        if i == 1 {
                            put_chunk(&mut out, b"IDAT", &[]);
                        }
                    }
                    put_chunk(&mut out, b"IEND", &[]);
                }
                kind => put_chunk(&mut out, kind, &bytes[data]),
            }
        }
        out
    }

    fn open(bytes: &[u8]) -> PngDecodeRows<&[u8]> {
        PngDecodeRows::new_bounded_streaming(bytes, &Limits::default()).unwrap()
    }

    /// Row `row` and all below it, and the places known after that.
    fn rows_from(bytes: &[u8], row: u32, restarts: &PngRestarts) -> Result<(Vec<u8>, PngRestarts), CodecError> {
        let mut rows = open(bytes).seek_rows(row, restarts)?;
        while rows.row() < row {
            rows.skip_row()?;
        }
        let mut out = Vec::new();
        while rows.row() < rows.header().height {
            out.extend_from_slice(rows.read_row()?);
        }
        Ok((out, rows.restarts().clone()))
    }

    #[test]
    fn rows_from_a_saved_place_are_the_rows_of_the_whole_image() {
        use png::BitDepth as D;
        use png::ColorType as C;
        let kinds = [
            Stored::new(C::Grayscale, D::One).key(&[0, 1]),
            Stored::new(C::Grayscale, D::Two),
            Stored::new(C::Grayscale, D::Four).key(&[0, 1]),
            Stored::new(C::Grayscale, D::Eight).key(&[0, 17]),
            Stored::new(C::Grayscale, D::Sixteen).key(&[17, 34]),
            Stored::new(C::GrayscaleAlpha, D::Eight),
            Stored::new(C::Rgb, D::Eight).key(&[0, 0, 0, 17, 0, 34]),
            Stored::new(C::Rgb, D::Sixteen),
            Stored::new(C::Rgba, D::Eight),
            Stored::new(C::Rgba, D::Sixteen),
            Stored::new(C::Indexed, D::One).palette(2),
            Stored::new(C::Indexed, D::Four).palette(9).key(&[0, 128]),
            Stored::new(C::Indexed, D::Eight).palette(60).key(&[200; 40]),
        ];
        let filters = [png::Filter::NoFilter, png::Filter::Sub, png::Filter::Up, png::Filter::Avg, png::Filter::Paeth, png::Filter::Adaptive];
        for (at, kind) in kinds.iter().enumerate() {
            for filter in filters {
                let bytes = kind.png(filter);
                let whole = crate::decode(&bytes).unwrap();
                let line = whole.data().len() / HEIGHT as usize;
                let (all, restarts) = rows_from(&bytes, 0, &PngRestarts::new(ROOM)).unwrap();
                assert!(all == whole.data(), "kind {at} {filter:?}");
                let places: Vec<u32> = restarts.rows().collect();
                assert!(!places.is_empty() && restarts.bytes() <= ROOM, "kind {at}");
                for row in [places[0], places[0] + 1, HEIGHT - 1] {
                    let start = open(&bytes).seek_rows(row, &restarts).unwrap().row();
                    assert_eq!(Some(&start), places.iter().rfind(|place| **place <= row));
                    let (rest, _) = rows_from(&bytes, row, &restarts).unwrap();
                    assert!(rest == whole.data()[row as usize * line..], "kind {at} {filter:?} from {row}");
                }
            }
        }
    }

    #[test]
    fn places_stay_within_their_bytes_and_belong_to_one_file() {
        let kind = Stored::new(png::ColorType::Rgb, png::BitDepth::Eight);
        let bytes = kind.png(png::Filter::Paeth);
        let one = Place::bytes(WIDTH as usize * 3);
        let places = |room| rows_from(&bytes, 0, &PngRestarts::new(room)).unwrap().1;
        assert_eq!(places(one - 1).rows().count(), 0);
        let three = places(3 * one);
        assert_eq!((three.rows().count(), three.bytes()), (3, 3 * one));

        // The same length and header, with other image data.
        let mut changed = bytes.clone();
        let (_, data) = image_data(&bytes).unwrap();
        changed[data.start + 10] ^= 1;
        assert_eq!(open(&changed).seek_rows(HEIGHT - 1, &three).unwrap().row(), 0);

        // The same size, with a transparent color.
        let other = kind.key(&[0, 0, 0, 17, 0, 34]).png(png::Filter::Paeth);
        let mut rows = open(&other).seek_rows(HEIGHT - 1, &three).unwrap();
        assert_eq!(rows.row(), 0);
        rows.skip_row().unwrap();
        let mut merged = three.clone();
        merged.merge(rows.restarts().clone());
        assert!(merged.rows().eq(three.rows()));
        // A read that saved nothing also has its file.
        let mut top = open(&other).seek_rows(0, &PngRestarts::new(3 * one)).unwrap().restarts().clone();
        top.merge(three.clone());
        assert_eq!(top.rows().count(), 0);
        assert!(open(&bytes).seek_rows(HEIGHT, &three).is_err());
    }

    #[test]
    fn chunks_after_the_image_data_do_not_change_a_later_seek() {
        let bytes = Stored::new(png::ColorType::Rgb, png::BitDepth::Eight).png(png::Filter::Sub);
        let mut turned = bytes[..bytes.len() - 12].to_vec();
        // One IFD entry: orientation 6.
        put_chunk(&mut turned, b"eXIf", b"MM\0*\0\0\0\x08\0\x01\x01\x12\0\x03\0\0\0\x01\0\x06\0\0\0\0\0\0");
        put_chunk(&mut turned, b"tRNS", &[0, 0, 0, 17, 0, 34]);
        put_chunk(&mut turned, b"IEND", &[]);
        let mut rows = open(&turned);
        let extras = rows.step_stream::<CodecError>(1, &mut || true, &mut |_, _| Ok(())).unwrap().unwrap();
        assert_eq!(extras.orientation, 6);
        let mut again = rows.seek_rows(0, &PngRestarts::new(0)).unwrap();
        assert_eq!(again.read_row().unwrap(), rows_from(&bytes, 0, &PngRestarts::new(0)).unwrap().0.split_at(WIDTH as usize * 3).0);
    }

    #[test]
    fn merged_reads_have_the_places_of_both() {
        let bytes = Stored::new(png::ColorType::Rgb, png::BitDepth::Eight).png(png::Filter::Sub);
        let (_, all) = rows_from(&bytes, 0, &PngRestarts::new(ROOM)).unwrap();
        let mut part = open(&bytes).seek_rows(0, &PngRestarts::new(ROOM)).unwrap();
        while part.row() < HEIGHT / 2 {
            part.skip_row().unwrap();
        }
        let part = part.restarts().clone();
        assert!((1..all.rows().count()).contains(&part.rows().count()));
        let mut merged = part;
        merged.merge(all.clone());
        assert!(merged.rows().eq(all.rows()));
        let mut empty = PngRestarts::new(ROOM);
        empty.merge(all.clone());
        assert!(empty.rows().eq(all.rows()));
    }

    /// A PNG that declares 1000 rows of 8 gray pixels, with the filtered rows `rows` as its image data.
    fn framed(rows: &[u8]) -> Vec<u8> {
        use std::io::Write;
        let mut zlib = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::fast());
        zlib.write_all(rows).unwrap();
        let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
        put_chunk(&mut out, b"IHDR", &[0, 0, 0, 8, 0, 0, 3, 232, 8, 0, 0, 0, 0]);
        put_chunk(&mut out, b"IDAT", &zlib.finish().unwrap());
        put_chunk(&mut out, b"IEND", &[]);
        out
    }

    #[test]
    fn places_are_at_least_their_bytes_apart() {
        // With room for all three places, a quarter of the rows is 768 bytes.
        assert_eq!(spacing(ROOM, 255, 12), Some(4));
        for (stride, height) in [(255, 12), (0, 5000), (1023, 7), (4000, 9), (9, 1000)] {
            let rows = spacing(usize::MAX, stride, height).expect("the image is larger than one place");
            assert!((stride as u64 + 1) * u64::from(rows) >= BYTES_PER_PLACE && rows <= height, "{stride} by {height}: {rows}");
        }
        assert_eq!(spacing(ROOM, 255, 3), None);
    }

    /// The compressed data ends without its end mark right after the last row, or with it in a chunk of its own.
    #[test]
    fn compressed_data_without_its_end_is_an_error_from_the_top_and_from_a_place() {
        let rows: Vec<u8> = (0..1000u32).flat_map(|y| [0, y as u8, 1, 2, 3, 4, 5, 6, 7]).collect();
        let mut zlib = flate2::Compress::new(flate2::Compression::fast(), true);
        let mut data = Vec::with_capacity(1 << 16);
        zlib.compress_vec(&rows, &mut data, flate2::FlushCompress::Sync).unwrap();
        let end = data.len();
        zlib.compress_vec(&[], &mut data, flate2::FlushCompress::Finish).unwrap();
        assert!(zlib.total_in() == rows.len() as u64 && data.len() > end);
        let png = |parts: &[&[u8]]| {
            let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
            put_chunk(&mut out, b"IHDR", &[0, 0, 0, 8, 0, 0, 3, 232, 8, 0, 0, 0, 0]);
            parts.iter().for_each(|part| put_chunk(&mut out, b"IDAT", part));
            put_chunk(&mut out, b"IEND", &[]);
            out
        };
        let last = |bytes: &[u8], known: &PngRestarts| rows_from(bytes, 999, known);
        let whole = png(&[&data[..end], &data[end..]]);
        let (row, _) = last(&whole, &PngRestarts::new(0)).unwrap();
        assert_eq!(row, [(999 % 256) as u8, 1, 2, 3, 4, 5, 6, 7]);
        let cut = png(&[&data[..end]]);
        let mut known = PngRestarts::new(ROOM);
        for from_top in [true, false] {
            let mut read = open(&cut).seek_rows(999, &known).unwrap();
            assert_eq!(read.row() == 0, from_top);
            while read.row() < 999 {
                read.skip_row().unwrap();
            }
            assert!(read.read_row().is_err() && read.row() == 1000);
            known = read.restarts().clone();
        }
        let (row, _) = last(&whole, &rows_from(&whole, 0, &PngRestarts::new(ROOM)).unwrap().1).unwrap();
        assert_eq!(row.len(), 8);
    }

    #[test]
    fn missing_rows_and_unknown_filters_are_errors_from_the_top_and_from_a_place() {
        let good: Vec<u8> = (0..1000u32).flat_map(|y| [0, y as u8, 1, 2, 3, 4, 5, 6, 7]).collect();
        let mut unknown = good.clone();
        unknown[900 * 9] = 5;
        for (rows, bad) in [(&good[..900 * 9], 900), (&unknown, 900), (&good, 1000)] {
            let bytes = framed(rows);
            let mut known = PngRestarts::new(ROOM);
            for from_top in [true, false] {
                let mut rows = open(&bytes).seek_rows(850, &known).unwrap();
                assert_eq!(rows.row() == 0, from_top);
                let read = std::iter::repeat_with(|| rows.skip_row()).take_while(Result::is_ok).count() as u32;
                assert_eq!(read, bad - open(&bytes).seek_rows(850, &known).unwrap().row());
                assert_eq!(rows.row(), 1000);
                assert!(rows.skip_row().is_err() && rows.read_row().is_err());
                known = rows.restarts().clone();
            }
        }
    }

    #[test]
    fn files_that_are_decoded_whole_are_refused() {
        let still = framed(&[0; 9000]);
        let ihdr = 8 + 25;
        let mut turned = still[..ihdr].to_vec();
        put_chunk(&mut turned, b"eXIf", b"MM\0*\0\0\0\x08\0\x01\x01\x12\0\x03\0\0\0\x01\0\x06\0\0\0\0\0\0");
        turned.extend(&still[ihdr..]);
        let image = crate::Image::from_u8(4, 4, crate::ChannelLayout::Gray, vec![9; 16]).unwrap();
        let options = crate::EncodeOptions { png_interlaced: true, ..Default::default() };
        let interlaced = crate::encode(&image, crate::Format::Png, &options).unwrap();
        let mut animated = Vec::new();
        let mut encoder = png::Encoder::new(&mut animated, 4, 4);
        encoder.set_animated(1, 0).unwrap();
        let mut writer = encoder.write_header().unwrap();
        writer.write_image_data(&[9; 16]).unwrap();
        writer.finish().unwrap();
        for bytes in [&turned, &interlaced, &animated] {
            assert!(open(bytes).seek_rows(0, &PngRestarts::new(ROOM)).is_err());
        }
        assert!(open(&still).seek_rows(0, &PngRestarts::new(ROOM)).is_ok());
    }

    #[test]
    fn a_palette_that_is_not_whole_colors_is_an_error() {
        let gray = framed(&[0; 9000]);
        let decoded = |palette: &[u8]| {
            let mut out = gray[..8].to_vec();
            put_chunk(&mut out, b"IHDR", &[0, 0, 0, 8, 0, 0, 3, 232, 8, 3, 0, 0, 0]);
            put_chunk(&mut out, b"PLTE", palette);
            out.extend(&gray[8 + 25..]);
            crate::decode(&out).map(|image| image.data()[..3].to_vec())
        };
        assert_eq!(decoded(&[1, 2, 3]).unwrap(), [1, 2, 3]);
        assert!(decoded(&[1, 2, 3, 4]).is_err());
        assert!(decoded(&[0; 257 * 3]).is_err());
    }

    #[test]
    fn a_match_from_before_the_image_data_is_an_error() {
        // One fixed block: the literal 0, a match of 3 bytes (code 257) at the distance with this code, and
        // the end.
        let inflated = |distance: u32| {
            let bits = [(0b011, 3), (0b0000_1100, 8), (0b100_0000, 7), (distance, 5), (0, 7)];
            let packed = bits.iter().rev().fold(0u32, |packed, (code, len)| (packed << len) | code);
            let mut data = vec![0x78, 0x01];
            data.extend(packed.to_le_bytes());
            Inflater::new().read(&data, &mut [0; 16]).map(|(_, given)| given)
        };
        assert_eq!(inflated(0).unwrap(), 4, "one byte back");
        assert!(inflated(0b11000).is_err(), "four bytes back");
    }

    #[test]
    fn damaged_image_data_is_an_error_from_the_top_and_from_a_place() {
        let bytes = Stored::new(png::ColorType::Rgb, png::BitDepth::Eight).png(png::Filter::Sub);
        // The checksums of the last two chunks.
        let (mut ends, mut at) = (Vec::new(), 8);
        while let Some((kind, data)) = chunk_at(&bytes, at) {
            at = data.end + 4;
            if &kind == b"IDAT" {
                ends.push(data.end);
            }
        }
        for end in &ends[ends.len() - 2..] {
            let mut damaged = bytes.clone();
            damaged[*end] ^= 1;
            let mut rows = open(&damaged).seek_rows(0, &PngRestarts::new(ROOM)).unwrap();
            while rows.row() < HEIGHT && rows.skip_row().is_ok() {}
            assert!(rows.skip_row().is_err());
            // The places saved before the damage.
            let saved = rows.restarts().clone();
            let last = saved.rows().last().unwrap();
            assert_eq!(open(&damaged).seek_rows(last, &saved).unwrap().row(), last);
            assert!(rows_from(&damaged, last, &saved).is_err());
        }

        // Without the end of the image data, and without the chunk after it.
        for len in [ends[ends.len() - 2], ends[ends.len() - 1] + 4] {
            let mut last = open(&bytes[..len]).seek_rows(0, &PngRestarts::new(ROOM)).unwrap().without_saving();
            let error = std::iter::repeat_with(|| last.skip_row()).take(HEIGHT as usize).find_map(Result::err);
            assert!(error.is_some() && last.read_row().is_err(), "{len} bytes");
            assert_eq!(last.restarts().rows().count(), 0);
        }
    }
}
