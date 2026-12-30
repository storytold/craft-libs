//! The images of a picture's QuickTime opcodes: the fields of `CompressedQuickTime` (0x8200) and
//! `UncompressedQuickTime` (0x8201), the image description, mattes, and the decoders of the
//! uncompressed RGB (`raw `), Animation (`rle `), Video (`rpza`), Graphics (`smc `) and Planar RGB
//! (`8BPS`) formats. JPEG, PNG, GIF and TIFF images are files of their own, decoded by
//! [`crate::dib`], and Cinepak (`cvid`) images are decoded by [`craft_video::cinepak`].
//!
//! The fields are listed in *Inside Macintosh: QuickTime*, chapter 3, the image description in the
//! QuickTime File Format, and the compressed formats at
//! <https://wiki.multimedia.cx/index.php/Apple_QuickTime_RLE>,
//! <https://wiki.multimedia.cx/index.php/Apple_RPZA>,
//! <https://wiki.multimedia.cx/index.php/Apple_SMC>,
//! <https://wiki.multimedia.cx/index.php/8BPS> and <https://multimedia.cx/mirror/cinepak.txt>.

use craft_video::cinepak;
use image::ImageFormat;
use kurbo::{Affine, Rect};

use super::{Be, PixMap, ROW_SLACK, color_table, crop_box};
use crate::dib::{self, Rgba};
use crate::{MAX_BITMAP_SIDE, MAX_PIXELS, limits};

/// The size of an image description without a color table.
const DESCRIPTION: usize = 86;

/// Image data and the description that tells how to read it.
pub(super) struct Coded<'a> {
    codec: [u8; 4],
    desc: &'a [u8],
    data: &'a [u8],
}

/// A compressed image, how it is placed and how it is drawn.
pub(super) struct Compressed<'a> {
    pub coded: Coded<'a>,
    pub xf: Affine,
    pub mode: u16,
    pub src: Rect,
    pub matte: Option<Matte<'a>>,
    /// The mask region, if any.
    pub mask: Option<&'a [u8]>,
}

/// An image whose pixels weigh the pixels of another one against what is below it.
pub(super) struct Matte<'a> {
    pub coded: Coded<'a>,
    /// The part of the matte that covers the source rectangle. Empty is the whole matte, whose
    /// first pixel covers the image's first.
    rect: Rect,
}

/// What the pixels of a matte that was applied are like.
#[derive(Default)]
pub(super) struct Faded {
    /// One has channels that differ.
    pub colored: bool,
    /// One is not black, so it takes weight away.
    pub hides: bool,
}

fn matrix(b: &mut Be) -> Option<Affine> {
    let mut m = [0.0; 9];
    for v in &mut m {
        *v = f64::from(b.i32()?) / 65536.0;
    }
    Some(Affine::new([m[0], m[1], m[3], m[4], m[6], m[7]]))
}

/// Read the image description at `b` and the `size` bytes of a matte after it. Neither is there for
/// size 0.
fn matte<'a>(d: &'a [u8], b: &mut Be, size: usize, rect: Rect) -> Option<Option<Matte<'a>>> {
    if size == 0 {
        return Some(None);
    }
    let start = b.pos;
    let id = usize::try_from(b.u32()?).ok()?;
    b.skip(id.checked_sub(4)?)?;
    let desc = d.get(start..b.pos)?;
    let at = b.pos;
    b.skip(size)?;
    let codec = Be::new(desc, 4).array().unwrap_or_default();
    Some(Some(Matte { coded: Coded { codec, desc, data: d.get(at..b.pos)? }, rect }))
}

/// The fields of opcode 0x8200.
pub(super) fn compressed(d: &[u8]) -> Option<Compressed<'_>> {
    let mut b = Be::new(d, 2);
    let xf = matrix(&mut b)?;
    let matte_size = usize::try_from(b.u32()?).ok()?;
    let matte_rect = b.rect()?;
    let mode = b.u16()?;
    let src = b.rect()?;
    b.skip(4)?;
    let mask = usize::try_from(b.u32()?).ok()?;
    let matte = matte(d, &mut b, matte_size, matte_rect)?;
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
    Some(Compressed { coded: Coded { codec, desc: d.get(start..at)?, data }, xf, mode, src, matte, mask })
}

/// The fields of opcode 0x8201 before its image: the matrix, the matte, and where the image's own
/// opcode starts.
pub(super) fn uncompressed(d: &[u8]) -> Option<(Affine, Option<Matte<'_>>, usize)> {
    let mut b = Be::new(d, 2);
    let xf = matrix(&mut b)?;
    let size = usize::try_from(b.u32()?).ok()?;
    let rect = b.rect()?;
    let matte = matte(d, &mut b, size, rect)?;
    Some((xf, matte, b.pos))
}

impl Matte<'_> {
    /// Fade the pixels of `img` inside `src` by the pixels of the decoded matte: black keeps a
    /// pixel, white clears it, and the levels between are weights, by the rule of `CopyDeepMask`
    /// in *Imaging With QuickDraw*, chapter 3
    /// (<https://dev.os9.ca/techpubs/mac/QuickDraw/QuickDraw-168.html>). Tells whether a pixel of
    /// the matte within the crop has differing channels or takes weight away. None leaves the
    /// image as it is: the matte does not cover the source, or has clear pixels over it.
    pub fn fade(&self, matte: &Rgba, img: &mut Rgba, src: Rect) -> Option<Faded> {
        let Some((x0, y0, x1, y1)) = crop_box(img.w, img.h, src) else {
            return Some(Faded::default());
        };
        let (src, rect) = (src.abs(), self.rect);
        let (dx, dy) = if rect.width() <= 0.0 || rect.height() <= 0.0 {
            (0.0, 0.0)
        } else if rect.size() == src.size() {
            (rect.x0 - src.x0, rect.y0 - src.y0)
        } else {
            return None;
        };
        let (left, top) = (x0 as f64 + dx, y0 as f64 + dy);
        if left < 0.0 || top < 0.0 {
            return None;
        }
        let (left, top) = (left as usize, top as usize);
        if left + (x1 - x0) > matte.w || top + (y1 - y0) > matte.h {
            return None;
        }
        let len = (x1 - x0) * 4;
        let weights = |y: usize| {
            let from = ((top + y) * matte.w + left) * 4;
            matte.px.get(from..from + len).map(|row| row.as_chunks::<4>().0)
        };
        if !(0..y1 - y0).all(|y| weights(y).is_some_and(|row| row.iter().all(|m| m[3] == 255))) {
            return None;
        }
        let mut faded = Faded::default();
        for y in 0..y1 - y0 {
            let to = ((y0 + y) * img.w + x0) * 4;
            let pixels = img.px.get_mut(to..to + len)?.as_chunks_mut::<4>().0;
            for (p, m) in pixels.iter_mut().zip(weights(y)?) {
                faded.colored |= m[0] != m[1] || m[1] != m[2];
                let sum: u32 = m[..3].iter().map(|c| u32::from(*c)).sum();
                faded.hides |= sum != 0;
                p[3] = ((u32::from(p[3]) * (765 - sum) + 382) / 765) as u8;
            }
        }
        Some(faded)
    }
}

impl Coded<'_> {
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
        let pixels = (w as u64).saturating_mul(h as u64);
        let (coding, cost) = match &self.codec {
            _ if file.is_some() => (Coding::File, dib::decode_cost(self.data, w, h)?),
            b"cvid" => {
                let cost = cinepak_cost(self.data, w, h)?;
                (self.cinepak()?, cost)
            }
            _ => (self.coding(w, h)?, pixels),
        };
        Some(Image { w, h, cost, coding, data: self.data })
    }

    /// How a Cinepak image is coded. Its 8-bit codebooks hold palette indexes when the image has 8
    /// bits a pixel, and gray levels otherwise.
    fn cinepak(&self) -> Option<Coding> {
        Some(Coding::Cinepak(if self.field(82)? == 8 { Some(self.palette(8, false)?) } else { None }))
    }

    /// How an image that is neither a file of its own nor Cinepak is coded.
    fn coding(&self, w: usize, h: usize) -> Option<Coding> {
        Some(match &self.codec {
            b"rpza" => Coding::Video,
            b"8BPS" => match self.depth()? {
                (8, Some(palette)) => Coding::Planar(1, Some(palette)),
                (24, _) => Coding::Planar(3, None),
                (32, _) => Coding::Planar(4, None),
                _ => return None,
            },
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
        })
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
    /// The number of planes, and the colors that the only one picks from.
    Planar(usize, Option<Vec<[u8; 3]>>),
    Cinepak(Option<Vec<[u8; 3]>>),
}

/// Unpacked rows of `row_bytes` bytes.
fn pixels((size, palette): (u16, Option<Vec<[u8; 3]>>), row_bytes: usize) -> PixMap {
    PixMap { row_bytes, bounds: Rect::ZERO, size, pack: if size == 24 { 2 } else { 1 }, cmps: 3, palette, packed: false }
}

impl Image<'_> {
    /// Decode the image while another one takes `beside` bytes. The caller has checked its size
    /// against the picture's limits.
    pub fn decode(&self, beside: usize) -> Option<Rgba> {
        let (d, w, h) = (self.data, self.w, self.h);
        if !matches!(self.coding, Coding::File) {
            dib::charge_decode(self.cost)?;
        }
        match &self.coding {
            Coding::File => dib::decode_beside(d, beside),
            Coding::Rows(map) => map.to_rgba(d, w, h, [0; 3], [255; 3]),
            Coding::Animation(map) => animation(d, map, w, h),
            Coding::Video => video(d, w, h),
            Coding::Graphics(palette) => graphics(d, palette, w, h),
            Coding::Planar(planes, palette) => planar(d, *planes, palette.as_deref(), w, h),
            Coding::Cinepak(palette) => cinepak(d, palette.as_deref(), (w, h), beside),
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

/// Planar RGB (`8BPS`): the packed length of each line of each plane, then the lines, red, green and
/// blue or palette indexes. A fourth plane, which only QuickTime's alpha modes use, is not read.
/// Pixels past the end of a short line stay clear.
fn planar(d: &[u8], planes: usize, palette: Option<&[[u8; 3]]>, w: usize, h: usize) -> Option<Rgba> {
    let lengths = d.get(..planes.checked_mul(h)?.checked_mul(2)?)?.as_chunks::<2>().0;
    let length = |line: usize| lengths.get(line).map(|b| usize::from(u16::from_be_bytes(*b)));
    let shown = planes.min(3);
    let mut starts = [0; 3];
    let mut next = lengths.len() * 2;
    for (plane, start) in starts.iter_mut().enumerate().take(shown) {
        *start = next;
        for y in 0..h {
            next = next.checked_add(length(plane * h + y)?)?;
        }
    }
    let mut out = Pixels::new(w, h)?;
    let mut rows = vec![0; shown.checked_mul(w)?];
    for y in 0..h {
        let mut painted = w;
        for ((plane, start), row) in starts.iter_mut().enumerate().zip(rows.chunks_exact_mut(w)) {
            let end = start.checked_add(length(plane * h + y)?)?;
            painted = painted.min(unpack_line(d.get(*start..end)?, row)?);
            *start = end;
        }
        for x in 0..painted {
            let value = |plane: usize| rows.get(plane * w + x).copied().unwrap_or_default();
            let color = match palette {
                Some(palette) => palette.get(usize::from(value(0))).copied().unwrap_or_default(),
                None => [value(0), value(1), value(2)],
            };
            out.put(x, y, color);
        }
    }
    Some(out.finish())
}

/// Unpack a line of a plane and give the pixels it holds. A counter below 128 comes before one more
/// literal than it counts, and any other repeats the next byte 257 less the counter times. None
/// when the line holds more pixels than the row or ends inside a run.
fn unpack_line(line: &[u8], row: &mut [u8]) -> Option<usize> {
    let (mut at, mut painted) = (0, 0);
    while let Some(&counter) = line.get(at) {
        let counter = usize::from(counter);
        at += 1;
        let count = if counter < 128 { counter + 1 } else { 257 - counter };
        let to = row.get_mut(painted..painted + count)?;
        if counter < 128 {
            to.copy_from_slice(line.get(at..at + count)?);
            at += count;
        } else {
            to.fill(*line.get(at)?);
            at += 1;
        }
        painted += count;
    }
    Some(painted)
}

/// The pixels the vectors of a Cinepak frame paint, if its strips cover the image of `w` × `h`: each
/// is as wide as the image and starts where the one before it ends. A frame is coded in blocks of
/// 4 × 4, so its size can be the image's rounded up to whole blocks. The decoder paints each block
/// whole, up to the edges of the frame, so a strip that starts inside the last blocks of the one
/// before it would paint over them, and the pixels of a short last strip count with its whole blocks.
fn cinepak_cost(d: &[u8], w: usize, h: usize) -> Option<u64> {
    let mut r = Be::new(d, 4);
    let (width, height) = (u32::from(r.u16()?), u32::from(r.u16()?));
    if !(w..=w.next_multiple_of(4)).contains(&(width as usize)) || !(h..=h.next_multiple_of(4)).contains(&(height as usize)) {
        return None;
    }
    let strips = r.u16()?;
    let mut offset = 10usize;
    let mut previous_bottom = 0;
    let mut cost = 0u64;
    for i in 0..strips {
        let strip = cinepak::StripHeader::parse(d.get(offset..)?).ok()?;
        let end = offset.checked_add(strip.size)?;
        cinepak_strip_vectors(d.get(offset..end)?)?;
        let (left, top, right, bottom) = strip.resolve_bounds(i == 0, previous_bottom, width, height).ok()?;
        if left != 0 || (right as usize) < w || top != previous_bottom {
            return None;
        }
        // A strip without rows inside the frame paints nothing.
        if top < bottom.min(height) {
            if !top.is_multiple_of(4) {
                return None;
            }
            let painted = |end: u32, side: u32| end.min(side).next_multiple_of(4).min(side);
            let down = painted(bottom, height) - top;
            cost = cost.saturating_add(u64::from(painted(right, width)) * u64::from(down));
        }
        previous_bottom = bottom;
        offset = end;
    }
    (previous_bottom as usize >= h).then_some(cost)
}

/// Check that a strip has one vector chunk that codes every block. A chunk of kind 0x31 can skip
/// blocks whose pixels come from the preceding frame.
fn cinepak_strip_vectors(strip: &[u8]) -> Option<()> {
    let mut chunks = strip.get(12..)?;
    let mut vectors = false;
    // Fewer bytes than a chunk's header are padding.
    while let Some(&[kind, a, b, c]) = chunks.first_chunk() {
        let size = u32::from_be_bytes([0, a, b, c]) as usize;
        if size < 4 {
            return None;
        }
        match kind {
            0x30 | 0x32 if !vectors => vectors = true,
            0x30..=0x32 => return None,
            _ => {}
        }
        chunks = chunks.get(size..)?;
    }
    vectors.then_some(())
}

/// Cinepak (`cvid`): one frame that needs no frame before it, decoded while another image takes
/// `beside` bytes.
fn cinepak(d: &[u8], palette: Option<&[[u8; 3]]>, (w, h): (usize, usize), beside: usize) -> Option<Rgba> {
    let mut r = Be::new(d, 4);
    let frame = cinepak::picture_bytes(r.u16()?.into(), r.u16()?.into())?;
    // The decoder keeps a copy of the frame it gives.
    let held = usize::try_from(frame.checked_mul(2)?).ok()?;
    if !limits::may_add(held.saturating_add(beside)) {
        return None;
    }
    let mut decoder = match palette {
        Some(palette) => cinepak::Decoder::with_palette_slice(palette.as_flattened()),
        None => cinepak::Decoder::new(),
    };
    let frame = decoder.decode(d).ok()?;
    drop(decoder);
    let mut out = Pixels::new(w, h)?;
    for y in 0..h {
        for x in 0..w {
            out.put(x, y, frame.pixel_rgb(x as u32, y as u32)?);
        }
    }
    Some(out.finish())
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
    fn a_cinepak_frame_costs_the_whole_blocks_that_its_strips_paint() {
        // A frame of `size` with a strip as wide as `right` between each top and bottom.
        let frame = |size: [u8; 2], right: u8, spans: &[[u8; 2]]| {
            let strips = spans.len() as u8;
            let mut frame = vec![0, 0, 0, 10 + 17 * strips, 0, size[0], 0, size[1], 0, strips];
            for &[top, bottom] in spans {
                frame.extend([0x10, 0, 0, 17, 0, top, 0, 0, 0, bottom, 0, right, 0x32, 0, 0, 5, 0]);
            }
            frame
        };
        assert_eq!(cinepak_cost(&frame([4, 4], 4, &[[0, 4]]), 3, 2), Some(16));
        assert_eq!(cinepak_cost(&frame([4, 4], 3, &[[0, 2]]), 3, 2), Some(16), "a strip as large as the image in a padded frame");
        assert_eq!(cinepak_cost(&frame([3, 2], 3, &[[0, 2]]), 3, 2), Some(6), "the frame cuts the block off");
        assert_eq!(cinepak_cost(&frame([3, 2], 4, &[[0, 4]]), 3, 2), Some(6), "a strip past the frame");
        assert_eq!(cinepak_cost(&frame([4, 8], 3, &[[0, 4], [4, 5]]), 3, 5), Some(32), "a short last strip");
        assert_eq!(cinepak_cost(&frame([4, 8], 4, &[[0, 5], [5, 5]]), 3, 5), Some(32), "a strip without rows");
        assert_eq!(cinepak_cost(&frame([4, 8], 4, &[[0, 1], [1, 8]]), 4, 8), None, "two strips in one block");
    }

    #[test]
    fn indexed_quicktime_rows_display_the_default_colors() {
        dib::set_decode_budget(dib::MAX_DECODE_PIXELS);
        let cases = [(2u16, [0x1b, 0], [[255u8; 3], [172; 3], [85; 3], [0; 3]]), (4, [0x1a, 0xef], [[252, 243, 5], [86, 44, 5], [64; 3], [0; 3]])];
        for (depth, data, expected) in cases {
            let mut desc = [0; DESCRIPTION];
            desc[32..34].copy_from_slice(&4u16.to_be_bytes());
            desc[34..36].copy_from_slice(&1u16.to_be_bytes());
            desc[82..84].copy_from_slice(&depth.to_be_bytes());
            desc[84..86].copy_from_slice(&(-1i16).to_be_bytes());
            let image = Coded { codec: *b"raw ", desc: &desc, data: &data };
            let row = image.image().unwrap().decode(0).unwrap();
            let expected: Vec<_> = expected.iter().flat_map(|&[r, g, b]| [r, g, b, 255]).collect();
            assert_eq!(row.px, expected, "{depth}-bit image");

            // A reference to another table must not silently use the system colors.
            let mut other_desc = desc;
            other_desc[84..86].copy_from_slice(&12u16.to_be_bytes());
            let other_table = Coded { desc: &other_desc, ..image };
            assert!(other_table.image().is_none());
        }
    }
}
