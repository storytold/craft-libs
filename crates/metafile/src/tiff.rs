//! TIFF images whose strips or tiles are fax (CCITT) or JPEG data, which [`crate::dib`] reads here.
//!
//! The size and the work of every strip and tile are known before one of them is decoded. A fax row is
//! decoded in time that follows its width and its code. A JPEG inside a TIFF has a size of its own, so
//! its frame header is read first and its cost follows that size, not the one the TIFF gives.

use std::borrow::Cow;

use craft_jpeg::Samples;
use craft_stream_codecs::{CcittParams, decode_ccitt_raw};
use craft_tiff::classic::{Ifd, Tiff, tags};

use crate::MAX_PIXELS;
use crate::dib::{JPEG_SCANS, MAX_COMPRESSED_SIDE, MAX_DECODE_PIXELS, PART_COST, Rgba};

/// Fields that `craft_tiff::classic` has no name for.
const FILL_ORDER: u16 = 266;
const T4_OPTIONS: u16 = 292;
const T6_OPTIONS: u16 = 293;
const INK_SET: u16 = 332;
const JPEG_TABLES: u16 = 347;

/// Most bytes in a JPEGTables value. All tables a JPEG can define take under 4 KiB.
const MAX_TABLES: usize = 65_536;

/// Most bytes that the decoder of one JPEG strip or tile may take. It refuses one that needs more
/// before it takes them.
const JPEG_MEMORY: u64 = 512 << 20;

/// The pixels that a byte of a JPEG's Huffman tables costs. The decoder makes a lookup table of 512
/// entries for each code table, which can be as short as 17 bytes.
const TABLE_COST: u64 = 64;

/// A TIFF file by who decodes it.
pub(crate) enum File<'a> {
    /// Fax or JPEG compression.
    Packed(Packed<'a>),
    /// Any other compression, or a directory that cannot be read.
    Other,
}

impl<'a> File<'a> {
    /// None for a file with fax or JPEG compression that is refused.
    pub fn read(bytes: &'a [u8]) -> Option<Self> {
        let Some(fields) = Fields::read(bytes) else { return Some(Self::Other) };
        match fields.one(tags::COMPRESSION, 1) {
            Some(compression @ (2 | 3 | 4 | 7)) => Packed::read(&fields, compression).map(Self::Packed),
            _ => Some(Self::Other),
        }
    }
}

/// The first directory of a TIFF file.
struct Fields<'a> {
    tiff: Tiff<'a>,
    ifd: Ifd,
}

impl<'a> Fields<'a> {
    fn read(bytes: &'a [u8]) -> Option<Self> {
        let (tiff, first) = Tiff::new(bytes).ok()?;
        let (ifd, _) = tiff.read_ifd(first, 0).ok()?;
        Some(Self { tiff, ifd })
    }

    /// The value of a field that has one, or `default` without the field.
    fn one(&self, tag: u16, default: u64) -> Option<u64> {
        let Some(entry) = self.ifd.get(tag) else { return Some(default) };
        if entry.count == 1 { self.tiff.uint(entry).ok() } else { None }
    }

    /// [`Fields::one`] for a size, which is not zero.
    fn side(&self, tag: u16) -> Option<u32> {
        u32::try_from(self.one(tag, 0)?).ok().filter(|side| *side > 0)
    }

    /// The `count` values of a field.
    fn list(&self, tag: u16, count: u64) -> Option<Vec<u64>> {
        let entry = self.ifd.get(tag).filter(|e| u64::from(e.count) == count)?;
        self.tiff.uints(entry).ok()
    }

    fn has_a_field_twice(&self) -> bool {
        let mut tags: Vec<u16> = self.ifd.entries.iter().map(|e| e.tag).collect();
        tags.sort_unstable();
        tags.windows(2).any(|pair| matches!(pair, [a, b] if a == b))
    }

    /// Whether every sample has `bits` bits. A file can give one value for all of them.
    fn samples_have(&self, bits: u64) -> bool {
        let Some(entry) = self.ifd.get(tags::BITS_PER_SAMPLE) else { return bits == 1 };
        (1..=4).contains(&entry.count) && self.tiff.uints(entry).is_ok_and(|all| all.iter().all(|b| *b == bits))
    }
}

/// What the samples of a pixel mean.
#[derive(Clone, Copy)]
enum Color {
    /// One sample, 0 for black.
    Gray,
    /// One sample, 0 for white.
    Inverted,
    Rgb,
    YCbCr,
    /// Cyan, magenta, yellow and black, 0 for no ink.
    Cmyk,
}

impl Color {
    fn samples(self) -> u8 {
        match self {
            Self::Gray | Self::Inverted => 1,
            Self::Rgb | Self::YCbCr => 3,
            Self::Cmyk => 4,
        }
    }

    /// The pixel of the samples that `craft_jpeg` gives. Its inks count from the other end: 255 for
    /// none.
    fn pixel(self, samples: &[u8]) -> [u8; 4] {
        let print = |ink: u8, black: u8| ((u16::from(ink) * u16::from(black) + 127) / 255) as u8;
        match (self, samples) {
            (Self::Inverted, [v]) => [255 - v, 255 - v, 255 - v, 255],
            (_, [v]) => [*v, *v, *v, 255],
            (Self::YCbCr, [y, cb, cr]) => {
                let (y, cb, cr) = (f32::from(*y), f32::from(*cb) - 128.0, f32::from(*cr) - 128.0);
                let [r, g, b] = [y + 1.402 * cr, y - 0.344_136 * cb - 0.714_136 * cr, y + 1.772 * cb].map(|v| v.round() as u8);
                [r, g, b, 255]
            }
            (_, [r, g, b]) => [*r, *g, *b, 255],
            (_, [c, m, y, k]) => [print(*c, *k), print(*m, *k), print(*y, *k), 255],
            _ => [0, 0, 0, 255],
        }
    }
}

enum Coding {
    Fax {
        params: CcittParams,
        /// The first pixel of a byte is in its lowest bit.
        lowest_first: bool,
    },
    /// The start marker and complete table segments that all the strips or tiles share.
    /// Empty when there are none.
    Jpeg { tables: Vec<u8> },
}

/// A TIFF image with fax or JPEG compression.
pub(crate) struct Packed<'a> {
    file: &'a [u8],
    size: (u32, u32),
    /// The size of a strip or a tile.
    part: (u32, u32),
    offsets: Vec<u64>,
    lengths: Vec<u64>,
    coding: Coding,
    color: Color,
}

/// A strip or a tile: its bytes, its corner, and how many of its columns and rows are in the image.
struct Part<'a> {
    data: &'a [u8],
    x: u32,
    y: u32,
    cols: u32,
    rows: u32,
}

impl<'a> Packed<'a> {
    fn read(fields: &Fields<'a>, compression: u64) -> Option<Self> {
        if fields.has_a_field_twice() {
            return None;
        }
        let size @ (w, h) = (fields.side(tags::IMAGE_WIDTH)?, fields.side(tags::IMAGE_LENGTH)?);
        let tiled = fields.ifd.get(tags::TILE_WIDTH).is_some();
        let (part, offsets, lengths) = if tiled {
            ((fields.side(tags::TILE_WIDTH)?, fields.side(tags::TILE_LENGTH)?), tags::TILE_OFFSETS, tags::TILE_BYTE_COUNTS)
        } else {
            let rows = fields.one(tags::ROWS_PER_STRIP, u64::from(h))?.min(u64::from(h));
            ((w, u32::try_from(rows).ok().filter(|r| *r > 0)?), tags::STRIP_OFFSETS, tags::STRIP_BYTE_COUNTS)
        };
        let count = u64::from(w.div_ceil(part.0)) * u64::from(h.div_ceil(part.1));
        if count > MAX_DECODE_PIXELS / PART_COST {
            return None;
        }
        let (offsets, lengths) = (fields.list(offsets, count)?, fields.list(lengths, count)?);
        let file = fields.tiff.data;
        // Strips and tiles that share bytes would have them decoded more than once.
        if lengths.iter().copied().fold(0, u64::saturating_add) > file.len() as u64 {
            return None;
        }
        let color = match fields.one(tags::PHOTOMETRIC, u64::MAX)? {
            0 => Color::Inverted,
            1 => Color::Gray,
            2 => Color::Rgb,
            5 if fields.one(INK_SET, 1)? == 1 => Color::Cmyk,
            6 => Color::YCbCr,
            _ => return None,
        };
        let samples = u64::from(color.samples());
        // A strip or tile with one sample a pixel is the same in both arrangements of the samples.
        let together = samples == 1 || fields.one(tags::PLANAR_CONFIGURATION, 1)? == 1;
        if fields.one(tags::SAMPLES_PER_PIXEL, 1)? != samples || !together {
            return None;
        }
        let coding = if compression == 7 { jpeg_coding(fields)? } else { fax_coding(fields, compression, part.0)? };
        if !fields.samples_have(if compression == 7 { 8 } else { 1 }) || (compression != 7 && samples != 1) {
            return None;
        }
        Some(Self { file, size, part, offsets, lengths, coding, color })
    }

    pub fn size(&self) -> (usize, usize) {
        (self.size.0 as usize, self.size.1 as usize)
    }

    fn part(&self, index: usize) -> Option<Part<'a>> {
        let ((w, h), (across, down)) = (self.size, self.part);
        let columns = w.div_ceil(across);
        let index32 = u32::try_from(index).ok()?;
        let (x, y) = ((index32 % columns) * across, (index32 / columns) * down);
        let start = usize::try_from(*self.offsets.get(index)?).ok()?;
        let end = start.checked_add(usize::try_from(*self.lengths.get(index)?).ok()?)?;
        Some(Part { data: self.file.get(start..end)?, x, y, cols: across.min(w - x), rows: down.min(h - y) })
    }

    /// The pixels that decoding the image costs, and the bytes that its decoder holds at most beside
    /// the image. Each strip or tile costs [`PART_COST`], a pixel for each of its bytes (four for fax),
    /// and its own pixels. A JPEG's pixels are those of its whole blocks, and count again for every
    /// [`JPEG_SCANS`] scans after its first. Its Huffman tables cost [`TABLE_COST`]. None for an image
    /// over the limits, or for a strip or tile that is outside the file, that is no JPEG file or whose
    /// JPEG does not cover it.
    pub fn work(&self) -> Option<(u64, usize)> {
        let (w, h) = self.size;
        let image = u64::from(w) * u64::from(h);
        if w.max(h).max(self.part.0).max(self.part.1) > MAX_COMPRESSED_SIDE || image > MAX_PIXELS as u64 {
            return None;
        }
        let shared = match &self.coding {
            Coding::Jpeg { tables } => marker_cost(tables).1.saturating_add(tables.len() as u64),
            Coding::Fax { .. } => 0,
        };
        let (mut cost, mut memory) = (image, 0);
        for index in 0..self.offsets.len() {
            let part = self.part(index)?;
            let (pixels, decoder) = match &self.coding {
                Coding::Fax { .. } => {
                    // The decoder doubles its output capacity as it grows and, after an error, decodes again into a second vector.
                    // It also keeps two lists of 8-byte color changes, up to one per column each, with doubled capacity.
                    let columns = u64::from(self.part.0);
                    (self.fax_cost(&part), 4 * columns.div_ceil(8) * u64::from(part.rows) + 64 * columns)
                }
                Coding::Jpeg { .. } => self.jpeg_cost(&part)?,
            };
            // Fax can copy the data with its bits turned around. JPEG keeps the shared tables beside the joined strip or tile.
            let copy = match &self.coding {
                Coding::Fax { lowest_first: true, .. } => part.data.len(),
                Coding::Jpeg { tables } if !tables.is_empty() => 2 * tables.len() + part.data.len(),
                _ => 0,
            };
            let held = decoder.saturating_add(copy as u64);
            cost = cost.saturating_add(PART_COST).saturating_add(shared).saturating_add(pixels);
            if cost > MAX_DECODE_PIXELS {
                return None;
            }
            memory = held.max(memory);
        }
        Some((cost, usize::try_from(memory).ok()?))
    }

    /// The image. The caller has checked [`Packed::work`] first.
    pub fn decode(&self) -> Option<Rgba> {
        let (w, h) = self.size();
        let mut px = vec![0; w.checked_mul(h)?.checked_mul(4)?];
        for index in 0..self.offsets.len() {
            let part = self.part(index)?;
            match &self.coding {
                Coding::Fax { params, lowest_first } => self.decode_fax(&part, params, *lowest_first, &mut px)?,
                Coding::Jpeg { tables } => self.decode_jpeg(&part, tables, &mut px)?,
            }
        }
        Some(Rgba { w, h, px })
    }

    /// The pixels of the image that row `row` of `part` fills.
    fn line<'p>(&self, part: &Part, row: u32, px: &'p mut [u8]) -> Option<&'p mut [[u8; 4]]> {
        let start = (part.y + row) as usize * self.size.0 as usize + part.x as usize;
        let line = px.get_mut(start * 4..(start + part.cols as usize) * 4)?;
        Some(line.as_chunks_mut::<4>().0)
    }

    fn fax_cost(&self, part: &Part) -> u64 {
        let pixels = u64::from(self.part.0).saturating_mul(u64::from(part.rows));
        pixels.saturating_add((part.data.len() as u64).saturating_mul(4))
    }

    /// A Group 4 encoder can end the block before the last rows, which are then white in the code.
    /// None for code that is damaged or cut short.
    fn decode_fax(&self, part: &Part, params: &CcittParams, lowest_first: bool, px: &mut [u8]) -> Option<()> {
        let data: Cow<[u8]> = if lowest_first { part.data.iter().map(|b| b.reverse_bits()).collect() } else { part.data.into() };
        // The decoder has no count of its own work: `Packed::work` charged its rows and its code.
        let decoded = decode_ccitt_raw(&data, params, part.rows).ok()?;
        if decoded.error.is_some() || (decoded.rows_decoded < part.rows && (params.k >= 0 || !ends_with_block_end(&data))) {
            return None;
        }
        // A bit that is set is white in the code, whatever color the image gives it.
        let bits = decoded.data;
        let stride = (self.part.0 as usize).div_ceil(8);
        let paper = matches!(self.color, Color::Inverted);
        for row in 0..part.rows {
            let at = row as usize * stride;
            let coded = bits.get(at..at + stride);
            for (x, pixel) in self.line(part, row, px)?.iter_mut().enumerate() {
                let white = coded.and_then(|line| line.get(x / 8)).is_none_or(|byte| byte & (0x80 >> (x % 8)) != 0);
                let v = if white == paper { 255 } else { 0 };
                *pixel = [v, v, v, 255];
            }
        }
        Some(())
    }

    fn jpeg_cost(&self, part: &Part) -> Option<(u64, u64)> {
        let frame = Frame::read(part.data)?;
        let covers = frame.width == self.part.0 && frame.height >= part.rows && frame.components == self.color.samples();
        if !covers || u64::from(frame.width) * u64::from(frame.height) > MAX_PIXELS as u64 {
            return None;
        }
        let (scans, tables) = marker_cost(part.data);
        let pixels = frame.pixels.saturating_mul(1 + scans.saturating_sub(1) / JPEG_SCANS);
        Some((pixels.saturating_add(tables).saturating_add(part.data.len() as u64), frame.memory))
    }

    fn decode_jpeg(&self, part: &Part, tables: &[u8], px: &mut [u8]) -> Option<()> {
        if !segments(part.data).any(|(kind, _)| kind == 0xD9) {
            return None;
        }
        // The tables take the place of the start marker.
        let jpeg: Cow<[u8]> = if tables.is_empty() { part.data.into() } else { [tables, part.data.get(2..)?].concat().into() };
        let frame = Frame::read(part.data)?;
        let mut limits = craft_jpeg::Limits::default();
        limits.max_pixels = u64::from(frame.width) * u64::from(frame.height);
        limits.max_alloc = JPEG_MEMORY;
        // Without a conversion of its colors. The TIFF says what they are, whatever the markers and the
        // component names of the JPEG say.
        let image = craft_jpeg::decode(&jpeg, &limits, Some(0)).ok()?;
        let Samples::U8(samples) = image.samples else { return None };
        if image.damaged || (image.width, image.components) != (self.part.0, self.color.samples()) || image.height < part.rows {
            return None;
        }
        let each = usize::from(image.components);
        for (row, line) in (0..part.rows).zip(samples.chunks_exact(image.width as usize * each)) {
            for (pixel, sample) in self.line(part, row, px)?.iter_mut().zip(line.chunks_exact(each)) {
                *pixel = self.color.pixel(sample);
            }
        }
        Some(())
    }
}

/// Whether the fax data ends with the Group 4 end-of-block code before any trailing zero bits.
fn ends_with_block_end(data: &[u8]) -> bool {
    let Some(last) = data.iter().rposition(|b| *b != 0) else { return false };
    let tail = match data[..=last] {
        [.., a, b, c, d] => u32::from_be_bytes([a, b, c, d]),
        [a, b, c] => return [a, b, c] == [0x00, 0x10, 0x01],
        _ => return false,
    };
    (tail >> tail.trailing_zeros()) & 0xFF_FFFF == 0x00_1001
}

/// None for the uncompressed mode of Group 3 and Group 4, which the decoder does not read.
fn fax_coding(fields: &Fields, compression: u64, columns: u32) -> Option<Coding> {
    let base = CcittParams { columns: columns.into(), ..CcittParams::default() };
    let params = match compression {
        // Rows of Group 3 codes that each start on a byte, without codes for their ends.
        2 => CcittParams { k: 0, encoded_byte_align: true, end_of_block: false, ..base },
        3 => {
            let options = fields.one(T4_OPTIONS, 0)?;
            if options & 2 != 0 {
                return None;
            }
            CcittParams { k: i64::from(options & 1 != 0), end_of_line: true, ..base }
        }
        _ if fields.one(T6_OPTIONS, 0)? & 2 != 0 => return None,
        _ => CcittParams { k: -1, ..base },
    };
    let lowest_first = match fields.one(FILL_ORDER, 1)? {
        1 => false,
        2 => true,
        _ => return None,
    };
    Some(Coding::Fax { params, lowest_first })
}

/// None when the shared tables exceed the size limit, lack a start marker, or contain an unexpected segment.
fn jpeg_coding(fields: &Fields) -> Option<Coding> {
    let Some(entry) = fields.ifd.get(JPEG_TABLES) else { return Some(Coding::Jpeg { tables: Vec::new() }) };
    let data = fields.tiff.value_bytes(entry).ok()?;
    let start = [0xFF, 0xD8];
    if data.len() > MAX_TABLES || !data.starts_with(&start) {
        return None;
    }
    let mut tables = start.to_vec();
    for (kind, segment) in segments(data) {
        match kind {
            0xDB | 0xC4 | 0xCC | 0xDD => {
                let length = u16::try_from(segment.len() + 2).ok()?;
                tables.extend([0xFF, kind]);
                tables.extend(length.to_be_bytes());
                tables.extend_from_slice(segment);
            }
            0xD9 | 0xE0..=0xEF | 0xFE => {}
            _ => return None,
        }
    }
    Some(Coding::Jpeg { tables })
}

/// What the frame header of a JPEG with 8-bit samples says.
struct Frame {
    width: u32,
    height: u32,
    components: u8,
    /// The pixels of the frame with its blocks whole.
    pixels: u64,
    /// The bytes that the decoder holds at most: 12 for each sample of the whole blocks (it keeps the
    /// coefficient and the value of all of them, or three rows of blocks), 36 for each component in
    /// each column and row (the maps and lines of an enlarged component), the image, and a band of it.
    memory: u64,
}

impl Frame {
    /// None for data that is no JPEG or has no such frame header before its first scan.
    fn read(jpeg: &[u8]) -> Option<Self> {
        if !jpeg.starts_with(&[0xFF, 0xD8]) {
            return None;
        }
        let is_frame = |kind| matches!(kind, 0xC0..=0xCF) && !matches!(kind, 0xC4 | 0xC8 | 0xCC);
        let (_, segment) = segments(jpeg).take_while(|(kind, _)| *kind != 0xDA).find(|(kind, _)| is_frame(*kind))?;
        let [8, h1, h2, w1, w2, components, rest @ ..] = segment else { return None };
        let sampling = rest.as_chunks::<3>().0.get(..usize::from(*components))?;
        let factors = || sampling.iter().map(|[_, factors, _]| (u64::from(factors >> 4), u64::from(factors & 15)));
        if factors().any(|(across, down)| !(1..=4).contains(&across) || !(1..=4).contains(&down)) {
            return None;
        }
        let (across, down) = (factors().map(|f| f.0).max()?, factors().map(|f| f.1).max()?);
        let (width, height) = (u16::from_be_bytes([*w1, *w2]), u16::from_be_bytes([*h1, *h2]));
        let units = u64::from(width).div_ceil(8 * across) * u64::from(height).div_ceil(8 * down);
        let samples = units * 64 * factors().map(|(a, d)| a * d).sum::<u64>();
        let (w, h, each) = (u64::from(width), u64::from(height), u64::from(*components));
        let decoder = samples * 12 + (w + h) * each * 36 + w * h * each * 2;
        Some(Self {
            width: width.into(),
            height: height.into(),
            components: *components,
            pixels: units * 64 * across * down,
            memory: decoder.min(JPEG_MEMORY),
        })
    }
}

/// The segments of a JPEG through its end marker, each with the second byte of its marker and the
/// bytes after its length. The end marker has no bytes. The iterator skips scan data and bytes between segments.
fn segments(jpeg: &[u8]) -> impl Iterator<Item = (u8, &[u8])> {
    let mut at = 2;
    std::iter::from_fn(move || -> Option<(u8, &[u8])> {
        loop {
            let rest = jpeg.get(at..)?;
            let [mark, kind] = *rest.first_chunk::<2>()?;
            match (mark, kind) {
                (0xFF, 0x00 | 0x01 | 0xD0..=0xD8) => at += 2,
                (0xFF, 0xD9) => {
                    at = jpeg.len();
                    return Some((kind, &[]));
                }
                (0xFF, 0x02..=0xFE) => {
                    let [_, _, a, b] = *rest.first_chunk::<4>()?;
                    let end = at + 2 + usize::from(u16::from_be_bytes([a, b]));
                    let segment = jpeg.get(at + 4..end)?;
                    at = end;
                    return Some((kind, segment));
                }
                _ => at += 1,
            }
        }
    })
}

/// The scans of a JPEG, and the pixels that its Huffman tables cost.
fn marker_cost(jpeg: &[u8]) -> (u64, u64) {
    let (mut scans, mut tables) = (0, 0);
    for (kind, segment) in segments(jpeg) {
        match kind {
            0xDA => scans += 1,
            0xC4 => tables += segment.len() as u64 * TABLE_COST,
            _ => {}
        }
    }
    (scans, tables)
}
