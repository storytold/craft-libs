//! The images of a picture's QuickTime opcodes: the fields of `CompressedQuickTime` (0x8200) and
//! `UncompressedQuickTime` (0x8201), the image description, and the decoders of the uncompressed
//! RGB (`raw `), Animation (`rle `), Video (`rpza`) and Graphics (`smc `) formats. JPEG, PNG, GIF
//! and TIFF images are files of their own, decoded by [`crate::dib`].
//!
//! The fields are listed in *Inside Macintosh: QuickTime*, chapter 3, the image description in the
//! QuickTime File Format, and the three compressed formats at
//! <https://wiki.multimedia.cx/index.php/Apple_QuickTime_RLE>,
//! <https://wiki.multimedia.cx/index.php/Apple_RPZA> and
//! <https://wiki.multimedia.cx/index.php/Apple_SMC>.

use image::ImageFormat;
use kurbo::{Affine, Rect};

use super::{Be, PixMap, ROW_SLACK, color_table};
use crate::dib::{self, Rgba};
use crate::{MAX_BITMAP_SIDE, MAX_PIXELS};

/// The size of an image description without a color table.
const DESCRIPTION: usize = 86;

/// A compressed image, how it is placed and how it is drawn.
pub(super) struct Compressed<'a> {
    codec: [u8; 4],
    pub xf: Affine,
    pub mode: u16,
    pub src: Rect,
    /// A mask image comes with it (not read).
    pub matte: bool,
    /// The mask region, if any.
    pub mask: Option<&'a [u8]>,
    desc: &'a [u8],
    data: &'a [u8],
}

fn matrix(b: &mut Be) -> Option<Affine> {
    let mut m = [0.0; 9];
    for v in &mut m {
        *v = f64::from(b.i32()?) / 65536.0;
    }
    Some(Affine::new([m[0], m[1], m[3], m[4], m[6], m[7]]))
}

/// Skip a matte of `size` bytes and the image description before it. Neither is there for size 0.
fn skip_matte(b: &mut Be, size: usize) -> Option<()> {
    if size == 0 {
        return Some(());
    }
    let id = usize::try_from(b.u32()?).ok()?;
    b.skip(id.checked_sub(4)?)?;
    b.skip(size)
}

/// The fields of opcode 0x8200.
pub(super) fn compressed(d: &[u8]) -> Option<Compressed<'_>> {
    let mut b = Be::new(d, 2);
    let xf = matrix(&mut b)?;
    let matte = usize::try_from(b.u32()?).ok()?;
    b.skip(8)?;
    let mode = b.u16()?;
    let src = b.rect()?;
    b.skip(4)?;
    let mask = usize::try_from(b.u32()?).ok()?;
    skip_matte(&mut b, matte)?;
    let mask_at = b.pos;
    b.skip(mask)?;
    let start = b.pos;
    let mask = if mask > 0 { Some(d.get(mask_at..start)?) } else { None };
    let id_size = usize::try_from(b.u32()?).ok()?;
    let codec = b.array::<4>()?;
    b.skip(36)?;
    let size = usize::try_from(b.u32()?).ok()?;
    let at = start.checked_add(id_size)?;
    let data = d.get(at..at.checked_add(size)?).or_else(|| d.get(at..))?;
    Some(Compressed { codec, xf, mode, src, matte: matte > 0, mask, desc: d.get(start..at)?, data })
}

/// The fields of opcode 0x8201 before its image: the matrix, whether a matte comes with it, and
/// where the image's own opcode starts.
pub(super) fn uncompressed(d: &[u8]) -> Option<(Affine, bool, usize)> {
    let mut b = Be::new(d, 2);
    let xf = matrix(&mut b)?;
    let matte = usize::try_from(b.u32()?).ok()?;
    b.skip(8)?;
    skip_matte(&mut b, matte)?;
    Some((xf, matte > 0, b.pos))
}

impl Compressed<'_> {
    fn field(&self, at: usize) -> Option<u16> {
        Be::new(self.desc, at).u16()
    }

    /// The image, when its format, depth and colors can be read. No pixel is decoded.
    pub fn image(&self) -> Option<Image<'_>> {
        let file = match &self.codec {
            b"jpeg" => Some(ImageFormat::Jpeg),
            b"png " => Some(ImageFormat::Png),
            b"gif " => Some(ImageFormat::Gif),
            b"tiff" => Some(ImageFormat::Tiff),
            _ => None,
        };
        let (w, h) = match file {
            Some(f) if image::guess_format(self.data).is_ok_and(|g| g == f) => dib::compressed_size(self.data)?,
            Some(_) => return None,
            None => (usize::from(self.field(32)?), usize::from(self.field(34)?)),
        };
        if w == 0 || h == 0 || w.max(h) > MAX_BITMAP_SIDE as usize || w.saturating_mul(h) > MAX_PIXELS {
            return None;
        }
        let cost = if file.is_some() { dib::decode_cost(self.data, w, h)? } else { (w as u64).saturating_mul(h as u64) };
        let coding = match &self.codec {
            _ if file.is_some() => Coding::File,
            b"rpza" => Coding::Video,
            b"smc " => match self.depth()? {
                (8, Some(palette)) => Coding::Graphics(palette),
                _ => return None,
            },
            b"rle " => match self.depth()? {
                (1, _) => return None,
                depth => Coding::Animation(pixels(depth, 0)),
            },
            b"raw " => {
                let depth = self.depth()?;
                let need = w.saturating_mul(usize::from(depth.0)).div_ceil(8);
                // Rows are padded to an even length; some writers pad them further.
                let own = self.data.len() / h;
                let exact = self.data.len().is_multiple_of(h) && (need..=need + ROW_SLACK).contains(&own);
                let row_bytes = if exact { own } else { need.next_multiple_of(2) };
                if self.data.len() < row_bytes.checked_mul(h)? {
                    return None;
                }
                Coding::Rows(pixels(depth, row_bytes))
            }
            _ => return None,
        };
        Some(Image { w, h, cost, coding, data: self.data })
    }

    /// The bits of a pixel, and the colors its value picks from when it has up to 8.
    fn depth(&self) -> Option<(u16, Option<Vec<[u8; 3]>>)> {
        let depth = self.field(82)?;
        // Depths past 32 are gray scales.
        let (bits, gray) = if depth > 32 { (depth - 32, true) } else { (depth, false) };
        match bits {
            1 | 2 | 4 | 8 => Some((bits, Some(self.palette(bits, gray)?))),
            16 | 24 | 32 if !gray => Some((bits, None)),
            _ => None,
        }
    }

    fn palette(&self, bits: u16, gray: bool) -> Option<Vec<[u8; 3]>> {
        let last = (1u32 << bits) - 1;
        if gray {
            return Some((0..=last).map(|i| [(255 - i * 255 / last) as u8; 3]).collect());
        }
        let table_id = self.field(84)?;
        if table_id == 0 {
            return color_table(&mut Be::new(self.desc, DESCRIPTION));
        }
        match bits {
            1 => Some(vec![[255; 3], [0; 3]]),
            2 if table_id == u16::MAX => Some(vec![[255; 3], [172; 3], [85; 3], [0; 3]]),
            4 if table_id == u16::MAX => Some(SYSTEM_PALETTE_4_BIT.to_vec()),
            8 => Some(system_palette()),
            _ => None,
        }
    }
}

/// An image that can be decoded, with its size.
pub(super) struct Image<'a> {
    pub w: usize,
    pub h: usize,
    /// The pixels that decoding it takes from the file's budget.
    pub cost: u64,
    coding: Coding,
    data: &'a [u8],
}

enum Coding {
    File,
    Rows(PixMap),
    Animation(PixMap),
    Video,
    Graphics(Vec<[u8; 3]>),
}

/// Unpacked rows of `row_bytes` bytes.
fn pixels((size, palette): (u16, Option<Vec<[u8; 3]>>), row_bytes: usize) -> PixMap {
    PixMap { row_bytes, bounds: Rect::ZERO, size, pack: if size == 24 { 2 } else { 1 }, cmps: 3, palette, packed: false }
}

impl Image<'_> {
    /// Decode the image. The caller has checked its size against the picture's limits.
    pub fn decode(&self) -> Option<Rgba> {
        let (d, w, h) = (self.data, self.w, self.h);
        if !matches!(self.coding, Coding::File) {
            dib::charge_decode(self.cost)?;
        }
        match &self.coding {
            Coding::File => dib::decode_compressed(d),
            Coding::Rows(map) => map.to_rgba(d, w, h, [0; 3], [255; 3]),
            Coding::Animation(map) => animation(d, map, w, h),
            Coding::Video => video(d, w, h),
            Coding::Graphics(palette) => graphics(d, palette, w, h),
        }
    }
}

/// The 16 entries of the Macintosh's 4-bit system palette, in pixel index order.
const SYSTEM_PALETTE_4_BIT: [[u8; 3]; 16] = [
    [0xff, 0xff, 0xff],
    [0xfc, 0xf3, 0x05],
    [0xff, 0x64, 0x02],
    [0xdd, 0x08, 0x06],
    [0xf2, 0x08, 0x84],
    [0x46, 0x00, 0xa5],
    [0x00, 0x00, 0xd4],
    [0x02, 0xab, 0xea],
    [0x1f, 0xb7, 0x14],
    [0x00, 0x64, 0x11],
    [0x56, 0x2c, 0x05],
    [0x90, 0x71, 0x3a],
    [0xc0, 0xc0, 0xc0],
    [0x80, 0x80, 0x80],
    [0x40, 0x40, 0x40],
    [0x00, 0x00, 0x00],
];

/// The Macintosh's 8-bit system palette: a 6 × 6 × 6 cube from white down, without its black; ten
/// steps each of red, green, blue and gray; and black.
fn system_palette() -> Vec<[u8; 3]> {
    const RAMP: [u8; 10] = [0xEE, 0xDD, 0xBB, 0xAA, 0x88, 0x77, 0x55, 0x44, 0x22, 0x11];
    let mut out: Vec<[u8; 3]> = (0..215u8).map(|i| [i / 36, i / 6 % 6, i % 6].map(|c| 255 - 0x33 * c)).collect();
    for on in [[1, 0, 0], [0, 1, 0], [0, 0, 1], [1, 1, 1]] {
        out.extend(RAMP.iter().map(|v| on.map(|c| c * v)));
    }
    out.push([0; 3]);
    out
}

/// The pixels an image paints; the rest stay clear.
struct Pixels {
    w: usize,
    h: usize,
    px: Vec<u8>,
}

impl Pixels {
    fn new(w: usize, h: usize) -> Option<Self> {
        Some(Self { w, h, px: vec![0; w.checked_mul(h)?.checked_mul(4)?] })
    }

    /// Paint a pixel. Blocks and runs may reach past the right and bottom sides.
    fn put(&mut self, x: usize, y: usize, [r, g, b]: [u8; 3]) {
        if x < self.w
            && y < self.h
            && let Some(p) = self.px.get_mut((y * self.w + x) * 4..(y * self.w + x) * 4 + 4)
        {
            p.copy_from_slice(&[r, g, b, 255]);
        }
    }

    fn finish(self) -> Rgba {
        Rgba { w: self.w, h: self.h, px: self.px }
    }
}

type Block = [[u8; 3]; 16];

/// An image painted in blocks of 4 × 4 pixels, left to right and top to bottom.
struct Blocks {
    out: Pixels,
    across: usize,
    count: usize,
    at: usize,
    /// The two blocks before this one. None is a skipped block.
    last: [Option<Block>; 2],
}

impl Blocks {
    fn new(w: usize, h: usize) -> Option<Self> {
        let across = w.div_ceil(4);
        Some(Self { across, count: across.checked_mul(h.div_ceil(4))?, at: 0, last: [None; 2], out: Pixels::new(w, h)? })
    }

    /// The next opcode, or `Some(None)` when every block is done or the data ends. None when there
    /// is no opcode at all.
    fn next_op(&self, r: &mut Be) -> Option<Option<u8>> {
        if self.at >= self.count {
            return Some(None);
        }
        let op = r.u8();
        (op.is_some() || self.at > 0).then_some(op)
    }

    fn put(&mut self, block: Option<Block>) {
        for (i, c) in block.iter().flatten().enumerate() {
            self.out.put(self.at % self.across * 4 + i % 4, self.at / self.across * 4 + i / 4, *c);
        }
        self.last = [self.last[1], block];
        self.at += 1;
    }
}

/// QuickTime Animation: lines of skips, runs and literals of units of 2 to 4 bytes. A run or skip
/// past the end of its line refuses the image, so the work follows the image's size.
fn animation(d: &[u8], map: &PixMap, w: usize, h: usize) -> Option<Rgba> {
    // The bytes and the pixels of a unit.
    let (bytes, pixels) = match map.size {
        2 => (4, 16),
        4 => (4, 8),
        8 => (4, 4),
        16 => (2, 1),
        24 => (3, 1),
        32 => (4, 1),
        _ => return None,
    };
    let mut r = Be::new(d, 4);
    let lines = if r.u16()? & 8 != 0 {
        let first = usize::from(r.u16()?);
        r.skip(2)?;
        let count = usize::from(r.u16()?);
        r.skip(2)?;
        first..first.checked_add(count).filter(|end| *end <= h)?
    } else {
        0..h
    };
    let mut out = Pixels::new(w, h)?;
    let units = w.div_ceil(pixels);
    for y in lines {
        let skip = usize::from(r.u8()?);
        // 0 ends the image.
        let Some(mut at) = skip.checked_sub(1) else { break };
        loop {
            // A skip can end at the end of the line. Checked after each one, `at` stays small.
            if at > units {
                return None;
            }
            let code = r.u8()? as i8;
            let count = usize::from(code.unsigned_abs());
            match code {
                -1 => break,
                0 => at += usize::from(r.u8()?).checked_sub(1)?,
                _ => {
                    if at + count > units {
                        return None;
                    }
                    let mut unit = r.bytes(bytes)?;
                    for i in 0..count {
                        if code > 0 && i > 0 {
                            unit = r.bytes(bytes)?;
                        }
                        for x in 0..pixels {
                            out.put((at + i) * pixels + x, y, map.pixel(unit, x, pixels, [0; 3], [255; 3])?);
                        }
                    }
                    at += count;
                }
            }
        }
    }
    Some(out.finish())
}

/// QuickTime Video (`rpza`): blocks of 4 × 4 pixels in one, four or sixteen 15-bit colors. Blocks
/// after the end of the data stay clear.
fn video(d: &[u8], w: usize, h: usize) -> Option<Rgba> {
    let mut out = Blocks::new(w, h)?;
    let mut r = Be::new(d, 4);
    while let Some(op) = out.next_op(&mut r)? {
        let count = usize::from(op & 31) + 1;
        // The first color of a block without an opcode, whose second word tells its kind.
        let first = if op & 0x80 == 0 { Some(u16::from_be_bytes([op, r.u8()?])) } else { None };
        match (first, op & 0xE0) {
            (None, 0x80) => (0..count).for_each(|_| out.put(None)),
            (None, 0xA0) => {
                let c = rgb(split(r.u16()?));
                (0..count).for_each(|_| out.put(Some([c; 16])));
            }
            (None, 0xC0) => {
                let a = r.u16()?;
                let four = four(a, r.u16()?);
                for _ in 0..count {
                    out.put(Some(indexed(four, r.array()?)));
                }
            }
            (Some(a), _) => {
                let b = r.u16()?;
                if b & 0x8000 != 0 {
                    out.put(Some(indexed(four(a, b), r.array()?)));
                } else {
                    let mut colors = [rgb(split(a)); 16];
                    for (i, c) in colors.iter_mut().enumerate().skip(1) {
                        *c = rgb(split(if i == 1 { b } else { r.u16()? }));
                    }
                    out.put(Some(colors));
                }
            }
            _ => return None,
        }
    }
    Some(out.out.finish())
}

/// The last 256 sets of colors an `smc ` image named.
struct Cache<const N: usize> {
    sets: [[u8; N]; 256],
    next: u8,
}

impl<const N: usize> Cache<N> {
    const NEW: Self = Self { sets: [[0; N]; 256], next: 0 };

    /// The set the data holds next, which the cache keeps, or the kept set it names.
    fn read(&mut self, r: &mut Be, kept: bool) -> Option<[u8; N]> {
        if kept {
            return self.sets.get(usize::from(r.u8()?)).copied();
        }
        let set = r.array()?;
        *self.sets.get_mut(usize::from(self.next))? = set;
        self.next = self.next.wrapping_add(1);
        Some(set)
    }
}

/// QuickTime Graphics (`smc `): blocks of 4 × 4 palette indexes, repeated or picked from sets of
/// one, two, four, eight or sixteen colors. Blocks after the end of the data stay clear.
fn graphics(d: &[u8], palette: &[[u8; 3]], w: usize, h: usize) -> Option<Rgba> {
    let mut out = Blocks::new(w, h)?;
    let mut r = Be::new(d, 4);
    let (mut pairs, mut quads, mut octets) = (Cache::<2>::NEW, Cache::<4>::NEW, Cache::<8>::NEW);
    let paint = |indexes: [u8; 16]| Some(indexes.map(|i| palette.get(usize::from(i)).copied().unwrap_or_default()));
    while let Some(op) = out.next_op(&mut r)? {
        let kind = op >> 4;
        let count = usize::from(if matches!(kind, 1 | 3 | 5 | 7) { r.u8()? } else { op & 15 }) + 1;
        match kind {
            0 | 1 => (0..count).for_each(|_| out.put(None)),
            2 | 3 => (0..count).for_each(|_| out.put(out.last[1])),
            4 | 5 => (0..2 * count).for_each(|_| out.put(out.last[0])),
            6 | 7 => {
                let c = r.u8()?;
                (0..count).for_each(|_| out.put(paint([c; 16])));
            }
            8 | 9 => {
                let set = pairs.read(&mut r, kind == 9)?;
                for _ in 0..count {
                    let bits = r.u16()?;
                    out.put(paint(std::array::from_fn(|i| set[usize::from(bits >> (15 - i) & 1)])));
                }
            }
            10 | 11 => {
                let set = quads.read(&mut r, kind == 11)?;
                for _ in 0..count {
                    let bits = r.u32()?;
                    out.put(paint(std::array::from_fn(|i| set[(bits >> (30 - 2 * i) & 3) as usize])));
                }
            }
            12 | 13 => {
                let set = octets.read(&mut r, kind == 13)?;
                for _ in 0..count {
                    // The low nibble of each word belongs to the last two rows.
                    let [a, b, c] = [r.u16()?, r.u16()?, r.u16()?].map(u64::from);
                    let bits = (a >> 4) << 36 | (b >> 4) << 24 | (c >> 4) << 12 | (a & 15) << 8 | (b & 15) << 4 | c & 15;
                    out.put(paint(std::array::from_fn(|i| set[(bits >> (45 - 3 * i) & 7) as usize])));
                }
            }
            14 => {
                for _ in 0..count {
                    out.put(paint(r.array()?));
                }
            }
            _ => return None,
        }
    }
    Some(out.out.finish())
}

/// The 5-bit channels of a color.
fn split(c: u16) -> [u16; 3] {
    [c >> 10 & 31, c >> 5 & 31, c & 31]
}

fn rgb(c: [u16; 3]) -> [u8; 3] {
    c.map(|v| (v * 255 / 31) as u8)
}

/// The colors of a four-color block: `b`, two between, `a`.
fn four(a: u16, b: u16) -> [[u8; 3]; 4] {
    let (a, b) = (split(a), split(b));
    let mix = |wa: u16, wb: u16| [0, 1, 2].map(|i: usize| (wa * a[i] + wb * b[i]) >> 5);
    [rgb(b), rgb(mix(11, 21)), rgb(mix(21, 11)), rgb(a)]
}

/// A block's pixels from its rows of 2-bit indexes.
fn indexed(colors: [[u8; 3]; 4], rows: [u8; 4]) -> [[u8; 3]; 16] {
    std::array::from_fn(|i| colors[usize::from(rows[i / 4] >> (6 - i % 4 * 2) & 3)])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn indexed_quicktime_rows_display_the_default_colors() {
        dib::set_decode_budget(dib::MAX_DECODE_PIXELS);
        let cases: [(u16, u16, &[u8], &[[u8; 3]]); 2] =
            [(2, 4, &[0x1b, 0], &[[255; 3], [172; 3], [85; 3], [0; 3]]), (4, 4, &[0x1a, 0xef], &[[252, 243, 5], [86, 44, 5], [64; 3], [0; 3]])];
        for (depth, width, data, expected) in cases {
            let mut desc = [0; DESCRIPTION];
            desc[32..34].copy_from_slice(&width.to_be_bytes());
            desc[34..36].copy_from_slice(&1u16.to_be_bytes());
            desc[82..84].copy_from_slice(&depth.to_be_bytes());
            desc[84..86].copy_from_slice(&(-1i16).to_be_bytes());
            let image = Compressed { codec: *b"raw ", xf: Affine::IDENTITY, mode: 0, src: Rect::ZERO, matte: false, mask: None, desc: &desc, data };
            let row = image.image().unwrap().decode().unwrap();
            let expected: Vec<_> = expected.iter().flat_map(|&[r, g, b]| [r, g, b, 255]).collect();
            assert_eq!(row.px, expected, "{depth}-bit image");

            // A reference to another table must not silently use the system colors.
            let mut other_desc = desc;
            other_desc[84..86].copy_from_slice(&12u16.to_be_bytes());
            let other_table = Compressed { desc: &other_desc, ..image };
            assert!(other_table.image().is_none());
        }
    }
}
