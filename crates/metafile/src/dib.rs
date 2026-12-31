//! Device-independent bitmaps. BITMAPINFOHEADER DIBs at 1/4/8/16/24/32 bpp with BI_RGB or BI_BITFIELDS,
//! BITMAPCOREHEADER DIBs at 1/4/8/24 bpp, and BI_JPEG and BI_PNG DIBs decode to RGBA8 rows, top-down.
//! RLE compression and V4/V5-only features are not decoded.

use std::borrow::Cow;

use crate::{MAX_BITMAP_SIDE, MAX_PIXELS, bytes::Bytes, limits, rop, tiff};

const BI_RGB: u32 = 0;
const BI_BITFIELDS: u32 = 3;
/// The bits are a whole JPEG or PNG file (MS-WMF 2.1.1.7).
const BI_JPEG: u32 = 4;
const BI_PNG: u32 = 5;
/// BITMAPCOREHEADER: 16-bit sizes, RGB triples in the palette, always bottom-up.
const CORE_HEADER: usize = 12;
/// Most palette entries a DIB can carry (the colour table never exceeds 2^8).
const MAX_PALETTE: usize = 256;

/// A decoded picture, rows top-down.
pub(crate) struct Rgba {
    pub w: usize,
    pub h: usize,
    pub px: Vec<u8>,
}

/// How a decoded bitmap combines with the destination.
#[derive(Clone, Copy)]
pub(crate) enum Blend {
    /// A raster operation (BITBLT, STRETCHDIB and friends).
    Rop(u32),
    /// EMR_ALPHABLEND: a constant alpha (0..=255), times the per-pixel alpha when `per_pixel` is set
    /// (AC_SRC_ALPHA: the source colours are premultiplied by it).
    Alpha { constant: u8, per_pixel: bool },
    /// EMR_TRANSPARENTBLT: a copy that leaves out the pixels of this color.
    Key([u8; 3]),
}

impl Blend {
    /// Whether the decoder must keep the 32-bit alpha byte of each pixel.
    pub fn per_pixel(self) -> bool {
        matches!(self, Blend::Alpha { per_pixel: true, .. })
    }
}

struct Header {
    w: usize,
    h: usize,
    top_down: bool,
    bpp: usize,
    masks: [u32; 3],
    pal_off: usize,
    pal_n: usize,
    /// Bytes per palette entry: 4 (BGRX), or 3 (BGR) under a core header.
    pal_entry: usize,
}

impl Header {
    fn read(info: Bytes) -> Option<Header> {
        let size = info.u32(0)? as usize;
        if size == CORE_HEADER {
            let (w, h, bpp) = (usize::from(info.u16(4)?), usize::from(info.u16(6)?), usize::from(info.u16(10)?));
            if w == 0 || h == 0 || !matches!(bpp, 1 | 4 | 8 | 24) {
                return None;
            }
            let pal_n = if bpp <= 8 { 1usize << bpp } else { 0 };
            return Some(Header { w, h, top_down: false, bpp, masks: [0xFF_0000, 0xFF00, 0xFF], pal_off: CORE_HEADER, pal_n, pal_entry: 3 });
        }
        let w = info.i32(4)?;
        let h = info.i32(8)?;
        let bpp = info.u16(14)? as usize;
        let comp = info.u32(16)?;
        let clr_used = info.u32(32)? as usize;
        if size < 40 || w <= 0 || h == 0 || !matches!(bpp, 1 | 4 | 8 | 16 | 24 | 32) || !matches!(comp, BI_RGB | BI_BITFIELDS) {
            return None;
        }
        let masks = if comp == BI_BITFIELDS {
            [info.u32(40)?, info.u32(44)?, info.u32(48)?]
        } else if bpp == 16 {
            [0x7C00, 0x03E0, 0x001F]
        } else {
            [0xFF_0000, 0xFF00, 0xFF]
        };
        let masks_len = if comp == BI_BITFIELDS && size == 40 { 12 } else { 0 };
        let pal_off = size.checked_add(masks_len)?;
        // Indexed formats take 2^bpp entries when clrUsed is 0. Deeper formats carry only the
        // entries clrUsed names (WMF DIBs can have them), still capped.
        let pal_n = match (bpp <= 8, clr_used) {
            (true, 0) => 1usize << bpp,
            (true, n) => n.min(1usize << bpp),
            (false, n) => n.min(MAX_PALETTE),
        };
        Some(Header { w: w as usize, h: h.unsigned_abs() as usize, top_down: h < 0, bpp, masks, pal_off, pal_n, pal_entry: 4 })
    }
}

/// Byte length of the info part (header, masks, palette) of a DIB, so the pixel bits follow it.
pub(crate) fn info_len(dib: Bytes) -> Option<usize> {
    if compression(dib).is_some() {
        // No palette: the bits are a whole image file.
        return Some(dib.u32(0)? as usize).filter(|n| *n >= 40);
    }
    let h = Header::read(dib)?;
    h.pal_off.checked_add(h.pal_n.checked_mul(h.pal_entry)?)
}

/// BI_JPEG or BI_PNG when the header says the bits are an image file.
fn compression(info: Bytes) -> Option<u32> {
    (info.u32(0)? >= 40).then(|| info.u32(16)).flatten().filter(|c| matches!(*c, BI_JPEG | BI_PNG))
}

/// The image file to decode: JPEG, PNG, GIF, TIFF or BMP. None for another format, some of which an
/// app's build of the `image` crate can also read, and for a TIFF that [`tiff_cost`] or
/// [`tiff::File::read`] refuses.
pub(crate) fn image_file(bytes: &[u8]) -> Option<Cow<'_, [u8]>> {
    match image::guess_format(bytes).ok()? {
        image::ImageFormat::Png => return Some(without_profile(bytes)),
        image::ImageFormat::Tiff => match tiff::File::read(bytes)? {
            tiff::File::Packed(_) => {}
            tiff::File::Other => tiff_cost(bytes, 1, 1).map(|_| ())?,
        },
        image::ImageFormat::Jpeg | image::ImageFormat::Gif | image::ImageFormat::Bmp => {}
        _ => return None,
    }
    Some(bytes.into())
}

/// The TIFF with fax or JPEG compression that `bytes` are, which the `image` crate does not decode
/// here.
fn packed_tiff(bytes: &[u8]) -> Option<tiff::Packed<'_>> {
    match tiff::File::read(bytes)? {
        tiff::File::Packed(packed) => Some(packed),
        tiff::File::Other => None,
    }
}

/// A PNG without its color profile, which the decoder would inflate with the header, to any size.
/// The profile is not used.
fn without_profile(bytes: &[u8]) -> Cow<'_, [u8]> {
    let mut out: Option<Vec<u8>> = None;
    let mut at = 8;
    // A chunk is the length of its data, its type, the data and a checksum.
    while let Some(&[a, b, c, d, ref kind @ ..]) = bytes.get(at..).and_then(|b| b.first_chunk::<8>()) {
        let end = at.saturating_add(u32::from_be_bytes([a, b, c, d]) as usize).saturating_add(12).min(bytes.len());
        match (kind, &mut out) {
            (b"IDAT", _) => break,
            (b"iCCP", None) => out = Some(bytes.get(..at).unwrap_or_default().to_vec()),
            (b"iCCP", _) | (_, None) => {}
            (_, Some(kept)) => kept.extend(bytes.get(at..end).unwrap_or_default()),
        }
        at = end;
    }
    let Some(mut kept) = out else { return bytes.into() };
    kept.extend(bytes.get(at..).unwrap_or_default());
    kept.into()
}

/// The width and height a JPEG or PNG file's header gives, without decoding any pixel. Unlike
/// [`decode_compressed`] it takes any side, with the same cap on what the decoder allocates.
pub(crate) fn compressed_size(bytes: &[u8]) -> Option<(usize, usize)> {
    let bytes = image_file(bytes)?;
    if let Some(packed) = packed_tiff(&bytes) {
        return Some(packed.size());
    }
    let mut r = image::ImageReader::new(std::io::Cursor::new(bytes)).with_guessed_format().ok()?;
    let mut limits = image::Limits::default();
    limits.max_alloc = Some((MAX_PIXELS * 4) as u64);
    r.limits(limits);
    let (w, h) = r.into_dimensions().ok()?;
    Some((w as usize, h as usize))
}

/// Decodes a JPEG or PNG file (the bits of a BI_JPEG or BI_PNG DIB, an EMF+ image) to top-down
/// RGBA. The size comes from the file's header first, so an image over the side or pixel cap is
/// refused before any pixel is decoded, and the decoder's own allocations are capped too.
pub(crate) fn decode_compressed(bytes: &[u8]) -> Option<Rgba> {
    decode_beside(bytes, 0)
}

/// [`decode_compressed`] while another image takes `beside` bytes.
pub(crate) fn decode_beside(bytes: &[u8], beside: usize) -> Option<Rgba> {
    let file = image_file(bytes)?;
    let bytes = file.as_ref();
    if let Some(packed) = packed_tiff(bytes) {
        let (cost, memory) = packed.work()?;
        charge_decode(cost)?;
        let (w, h) = packed.size();
        let bytes = (w * h * 4).saturating_add(memory).saturating_add(beside);
        return if limits::may_add(bytes) { packed.decode() } else { None };
    }
    craft_png::check_palette(bytes).ok()?;
    let reader = |left| {
        let data = Metered { data: std::io::Cursor::new(bytes), left };
        let mut r = image::ImageReader::new(data).with_guessed_format().ok()?;
        let mut limits = image::Limits::default();
        limits.max_image_width = Some(MAX_COMPRESSED_SIDE);
        limits.max_image_height = Some(MAX_COMPRESSED_SIDE);
        limits.max_alloc = Some((MAX_PIXELS * 4) as u64);
        r.limits(limits);
        Some(r)
    };
    let (w, h) = reader(u64::MAX)?.into_dimensions().ok()?;
    let (w, h) = (w as usize, h as usize);
    if w == 0 || h == 0 || w.checked_mul(h)? > MAX_PIXELS {
        return None;
    }
    // A few bytes of JPEG or PNG decode to millions of pixels, so the pixels of one file are
    // budgeted as a whole: an image past the budget is left out before it is decoded.
    let (cost, read, kept) = decode_work(bytes, w, h)?;
    charge_decode(cost)?;
    if !limits::may_add((kept * 4).saturating_add(beside)) {
        return None;
    }
    let img = reader(read)?.decode().ok()?.to_rgba8();
    Some(Rgba { w, h, px: img.into_raw() })
}

/// An image file that stops its decoder with an error once it has read `left` bytes. The strips or
/// tiles of a TIFF can all name the same bytes, so a decoder can read a file many times over. It
/// gives [`READ_AHEAD`] bytes at a time, so a decoder reads little past the end of a strip.
struct Metered<'a> {
    data: std::io::Cursor<&'a [u8]>,
    left: u64,
}

impl std::io::Read for Metered<'_> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        if self.left == 0 && !buf.is_empty() {
            return Err(std::io::Error::other("the image reads too much of its file"));
        }
        let len = buf.len().min(READ_AHEAD);
        let n = self.data.read(buf.get_mut(..len).unwrap_or_default())?;
        self.left = self.left.saturating_sub(n as u64);
        Ok(n)
    }
}

impl std::io::BufRead for Metered<'_> {
    fn fill_buf(&mut self) -> std::io::Result<&[u8]> {
        if self.left == 0 {
            return Err(std::io::Error::other("the image reads too much of its file"));
        }
        self.data.fill_buf()
    }

    fn consume(&mut self, n: usize) {
        self.data.consume(n);
        self.left = self.left.saturating_sub(n as u64);
    }
}

impl std::io::Seek for Metered<'_> {
    fn seek(&mut self, to: std::io::SeekFrom) -> std::io::Result<u64> {
        self.data.seek(to)
    }
}

/// The pixels a decoder goes through for an image file of `w` by `h` pixels: those, a GIF's first
/// frame when it does not fit in them, and the rest of the rows of a TIFF's tiles; the pixels again
/// for every [`JPEG_SCANS`] after a JPEG's first scan; and what [`tiff_cost`] says of a TIFF's
/// packed bytes. None for a file that is refused: more than [`MAX_PIXELS`] in the image and that GIF
/// frame (the decoder keeps both), more than [`MAX_DECODE_PIXELS`] in all, or a header that is cut
/// short or that [`tiff_cost`] refuses. A TIFF with fax or JPEG compression costs what
/// [`tiff::Packed::work`] says.
pub(crate) fn decode_cost(bytes: &[u8], w: usize, h: usize) -> Option<u64> {
    if let Some(packed) = packed_tiff(bytes) {
        return packed.work().map(|(cost, _)| cost);
    }
    decode_work(bytes, w, h).map(|(cost, _, _)| cost)
}

/// [`decode_cost`], the bytes the decoder may read, and the pixels it keeps.
fn decode_work(bytes: &[u8], w: usize, h: usize) -> Option<(u64, u64, usize)> {
    let image = (w as u64).checked_mul(h as u64)?;
    let (kept, more, read) = match image::guess_format(bytes) {
        Ok(image::ImageFormat::Jpeg) => {
            let scans = bytes.windows(2).filter(|m| **m == [0xFF, 0xDA]).count() as u64;
            (image, image.saturating_mul(scans.saturating_sub(1) / JPEG_SCANS), u64::MAX)
        }
        Ok(image::ImageFormat::Gif) => {
            let (fw, fh) = gif_frame(bytes)?;
            let frame = if fw <= w && fh <= h { 0 } else { (fw as u64).checked_mul(fh as u64)? };
            (image.checked_add(frame)?, 0, u64::MAX)
        }
        Ok(image::ImageFormat::Tiff) => {
            let (more, parts) = tiff_cost(bytes, w as u64, h as u64)?;
            (image, more, 4 * bytes.len() as u64 + (1 << 16) + parts * READ_AHEAD as u64)
        }
        _ => (image, 0, u64::MAX),
    };
    let cost = kept.saturating_add(more);
    (kept <= MAX_PIXELS as u64 && cost <= MAX_DECODE_PIXELS).then_some((cost, read, kept as usize))
}

/// The scans of a JPEG that cost as much as decoding its pixels once.
pub(crate) const JPEG_SCANS: u64 = 8;

/// Most bytes [`Metered`] gives at a time.
const READ_AHEAD: usize = 512;

/// The pixels that setting up the decoder of a compressed TIFF strip or tile costs.
pub(crate) const PART_COST: u64 = 4096;

/// Most samples a TIFF's pixel can have. The decoder inflates them all to use the first few.
const MAX_SAMPLES: u64 = 8;

/// The size of a GIF's first frame.
fn gif_frame(bytes: &[u8]) -> Option<(usize, usize)> {
    let table = |flags: u8| if flags & 0x80 != 0 { 6usize << (flags & 7) } else { 0 };
    let mut at = 13 + table(*bytes.get(10)?);
    let data = Bytes(bytes);
    // An extension is its label and blocks that begin with their length, up to an empty one.
    while *bytes.get(at)? == 0x21 {
        at += 2;
        while let n @ 1.. = *bytes.get(at)? {
            at += 1 + usize::from(n);
        }
        at += 1;
    }
    (*bytes.get(at)? == 0x2C).then_some(())?;
    Some((data.u16(at + 5)?.into(), data.u16(at + 7)?.into()))
}

/// What decoding a TIFF of `w` by `h` costs on top of its pixels, and the number of its strips or
/// tiles. The cost is the pixels of its tiles to the right of the image, in the image's rows (the
/// decoder stops at the last one), and for LZW or deflated strips or tiles a pixel for each byte of
/// the file and [`PART_COST`] for each part. None for JPEG and fax compression, which
/// [`tiff::Packed`] reads, more than [`MAX_SAMPLES`], tiles with samples that are neither color nor alpha (the
/// decoder goes over the image's whole row for each row of each tile), a tile side over
/// [`MAX_COMPRESSED_SIDE`], strips or tiles that hold more bytes together than the file, one of these
/// fields given twice or with a count that is not its own, and 64-bit offsets.
fn tiff_cost(bytes: &[u8], w: u64, h: u64) -> Option<(u64, u64)> {
    let big = bytes.starts_with(b"MM");
    let short = |at: usize| bytes.get(at..)?.first_chunk().map(|b| if big { u16::from_be_bytes(*b) } else { u16::from_le_bytes(*b) });
    let long = |at: usize| bytes.get(at..)?.first_chunk().map(|b| if big { u32::from_be_bytes(*b) } else { u32::from_le_bytes(*b) });
    // The sum of an entry's SHORT or LONG values. They are in the entry when they fit in it. The
    // entries that are read have no more bytes of values together than the file has.
    let mut left = bytes.len();
    let mut sum = |entry: usize| -> Option<u64> {
        let size = match short(entry + 2)? {
            3 => 2,
            4 => 4,
            _ => return None,
        };
        let len = (long(entry + 4)? as usize).checked_mul(size)?;
        left = left.checked_sub(len)?;
        let at = if len <= 4 { entry + 8 } else { long(entry + 8)? as usize };
        let values = at..at.checked_add(len)?;
        bytes.get(values.clone())?;
        values.step_by(size).map(|at| if size == 2 { short(at).map(u64::from) } else { long(at).map(u64::from) }).sum()
    };
    if short(2)? != 42 {
        return None;
    }
    let dir = long(4)? as usize;
    let file = bytes.len() as u64;
    // Compression, samples, the width and height of a tile, the bytes of the strips and of the tiles,
    // and the kinds of the extra samples, their formats and their bits.
    let mut fields = [259, 277, 322, 323, 279, 325, 338, 339, 258].map(|tag| (tag, None));
    let (mut parts, mut extras) = (0, 0);
    for i in 0..usize::from(short(dir)?) {
        let entry = dir.checked_add(2 + i * 12)?;
        let tag = short(entry)?;
        let Some((_, value)) = fields.iter_mut().find(|(t, _)| *t == tag) else { continue };
        let count = long(entry + 4)?;
        let most = match tag {
            279 | 325 => u32::MAX,
            258 | 338 | 339 => MAX_SAMPLES as u32,
            _ => 1,
        };
        if value.is_some() || count == 0 || count > most {
            return None;
        }
        *value = Some(sum(entry)?);
        match tag {
            279 | 325 => parts = u64::from(count).max(parts),
            338 => extras = count,
            _ => {}
        }
    }
    let [compression, samples, across, down, strips, tiles, extra, ..] = fields.map(|(_, value)| value);
    // One extra sample that is alpha, after three of color.
    let alpha = extras == 1 && matches!(extra, Some(1 | 2)) && samples == Some(4);
    if extras > 0 && !alpha && (across.is_some() || tiles.is_some()) {
        return None;
    }
    let (across, down) = (across.unwrap_or(1).max(1), down.unwrap_or(1).max(1));
    if matches!(compression, Some(3 | 4 | 7)) || samples > Some(MAX_SAMPLES) {
        return None;
    }
    if across.max(down) > MAX_COMPRESSED_SIDE.into() || strips.max(tiles) > Some(file) {
        return None;
    }
    let packed = matches!(compression, Some(5 | 8 | 0x80B2));
    let cost = if packed { file + parts * PART_COST } else { 0 };
    let right = w.checked_next_multiple_of(across)? - w;
    Some((right.checked_mul(h)?.checked_add(cost)?, parts))
}

/// Takes `pixels` from the file's decode budget. None, taking nothing, when too few are left.
pub(crate) fn charge_decode(pixels: u64) -> Option<()> {
    let left = decode_left().checked_sub(pixels)?;
    DECODE_LEFT.with(|d| d.set(left));
    Some(())
}

/// The pixels left in the file's decode budget.
pub(crate) fn decode_left() -> u64 {
    DECODE_LEFT.with(std::cell::Cell::get)
}

/// Pixels that one compressed image may decode to, and those of each chunk of a file
/// ([`crate::Limits`], nested metafiles included) together.
pub(crate) const MAX_DECODE_PIXELS: u64 = 1 << 28;

thread_local! {
    /// The pixels left for the file being parsed on this thread.
    static DECODE_LEFT: std::cell::Cell<u64> = const { std::cell::Cell::new(MAX_DECODE_PIXELS) };
}

/// Starts a file's decode budget (`MAX_DECODE_PIXELS` a chunk for every parse outside the tests).
pub(crate) fn set_decode_budget(pixels: u64) {
    DECODE_LEFT.with(|d| d.set(pixels));
}

/// Largest side of a JPEG or PNG image.
pub(crate) const MAX_COMPRESSED_SIDE: u32 = 1 << 15;

/// Decodes the part of a DIB that the source rectangle `src` = `[x, y, w, h]` selects and returns it
/// (top-down) with the part of the destination `dst` that it fills; see [`clip_rect`] for the
/// coordinates. `info` is the info part (header plus masks and palette) and `bits` the pixel bits. The
/// 32-bit alpha byte is kept only when `keep_alpha` is set (per-pixel alpha blends); otherwise pixels
/// are opaque. Only the clipped rows and columns are decoded, so the work and the memory follow the
/// crop, not the whole bitmap; the whole bitmap is still validated (size cap, palette, bits length).
/// None as well when the clipped width or height is over [`MAX_BITMAP_SIDE`], which no renderer draws.
pub(crate) fn decode_clip(info: Bytes, bits: Bytes, keep_alpha: bool, src: [i64; 4], dst: [f64; 4]) -> Option<(Rgba, [f64; 4])> {
    if compression(info).is_some() {
        // An image file has no bottom-up row order: the source rectangle counts from the top.
        let img = decode_compressed(bits.0)?;
        let (part, out) = clip_blit(&img, src, dst)?;
        let cap = MAX_BITMAP_SIDE as usize;
        return (part.w <= cap && part.h <= cap).then_some((part, out));
    }
    let hd = Header::read(info)?;
    let pixels = hd.w.checked_mul(hd.h)?;
    if pixels == 0 || pixels > MAX_PIXELS {
        return None;
    }
    let stride = hd.w.checked_mul(hd.bpp)?.checked_add(31)? / 32 * 4;
    let data = bits.slice(0, stride.checked_mul(hd.h)?)?;
    let pal = info.slice(hd.pal_off, hd.pal_n * hd.pal_entry)?;
    let (clip, out) = clip_rect(hd.w, hd.h, !hd.top_down, src, dst)?;
    // The renderers draw no bitmap with a side over the cap (`Item::take_pixels`); decoding one
    // would only fill the parse's memory budget with pixels nobody draws.
    let cap = MAX_BITMAP_SIDE as usize;
    if clip.x1 - clip.x0 > cap || clip.r1 - clip.r0 > cap {
        return None;
    }
    let (ow, oh) = (clip.x1 - clip.x0, clip.r1 - clip.r0);
    let len = ow.checked_mul(oh)?.checked_mul(4)?;
    if !limits::may_add(len) {
        return None;
    }
    let mut px = vec![0u8; len];
    // The depth, palette and masks are the same for every pixel: pick the row decoder once.
    let kind = RowKind::new(&hd, pal, keep_alpha);
    for (y, line) in (clip.r0..clip.r1).zip(px.chunks_exact_mut(ow * 4)) {
        let src_row = if hd.top_down { y } else { hd.h - 1 - y };
        let row = data.get(src_row * stride..(src_row + 1) * stride)?;
        kind.decode_row(row, clip.x0..clip.x1, line.as_chunks_mut::<4>().0)?;
    }
    Some((Rgba { w: ow, h: oh, px }, out))
}

/// The width, height and row order (true for bottom-up) a DIB's header gives, whatever its depth or
/// compression. A BI_JPEG or BI_PNG bitmap is measured by the image file in `bits`, as
/// [`decode_clip`] crops it, counted from the top. None when the header is not readable.
pub(crate) fn header_size(info: Bytes, bits: Option<Bytes>) -> Option<(usize, usize, bool)> {
    match info.u32(0)? {
        n if n as usize == CORE_HEADER => info.u16(4).zip(info.u16(6)).map(|(w, h)| (usize::from(w), usize::from(h), true)),
        _ if compression(info).is_some() => bits.and_then(|b| compressed_size(b.0)).map(|(w, h)| (w, h, false)),
        n if n >= 40 => info.i32(4).zip(info.i32(8)).and_then(|(w, h)| Some((usize::try_from(w).ok()?, h.unsigned_abs() as usize, h > 0))),
        _ => None,
    }
}

/// True when the header of `info` is readable and the source rectangle `src` (as [`decode_clip`]
/// takes it) covers none of the bitmap's pixels, or the bitmap has none: such a bitmap draws nothing,
/// so it is not counted as left out. The size comes from [`header_size`], so a bitmap the decoder
/// does not read is measured too.
pub(crate) fn crop_misses(info: Bytes, bits: Option<Bytes>, src: [i64; 4]) -> bool {
    header_size(info, bits).is_some_and(|(w, h, bottom_up)| w == 0 || h == 0 || clip_rect(w, h, bottom_up, src, [0.0, 0.0, 1.0, 1.0]).is_none())
}

/// True when a DIB's header is readable and gives it no pixels.
pub(crate) fn has_no_pixels(info: Bytes, bits: Option<Bytes>) -> bool {
    header_size(info, bits).is_some_and(|(w, h, _)| w == 0 || h == 0)
}

/// True when a `w` x `h` top-down image has no pixels, or the source rectangle `src` (as
/// [`clip_blit`] takes it) covers none of them.
pub(crate) fn src_misses(w: usize, h: usize, src: [i64; 4]) -> bool {
    w == 0 || h == 0 || clip_rect(w, h, false, src, [0.0, 0.0, 1.0, 1.0]).is_none()
}

/// How many pixels of a `w` x `h` top-down image the source rectangle `src` (as [`clip_blit`] takes
/// it) covers.
pub(crate) fn src_pixels(w: usize, h: usize, src: [i64; 4]) -> usize {
    clip_rect(w, h, false, src, [0.0, 0.0, 1.0, 1.0]).map_or(0, |(c, _)| (c.x1 - c.x0).saturating_mul(c.r1 - c.r0))
}

/// Decodes a one-bit mask DIB: white where it is set. The colors of its palette do not matter. None
/// for other depths, and once the file has used up its work budget.
pub(crate) fn decode_mask(info: Bytes, bits: Bytes) -> Option<Rgba> {
    let hd = Header::read(info).filter(|h| h.bpp == 1)?;
    if !crate::budget::spend(hd.w.checked_mul(hd.h).filter(|n| *n <= MAX_PIXELS)?) {
        return None;
    }
    let mut own = vec![0u8; 40];
    let height = i32::try_from(hd.h).ok()? * if hd.top_down { -1 } else { 1 };
    own.get_mut(..4)?.copy_from_slice(&40u32.to_le_bytes());
    own.get_mut(4..8)?.copy_from_slice(&i32::try_from(hd.w).ok()?.to_le_bytes());
    own.get_mut(8..12)?.copy_from_slice(&height.to_le_bytes());
    own.get_mut(12..16)?.copy_from_slice(&[1, 0, 1, 0]);
    own.extend([0, 0, 0, 0, 255, 255, 255, 0]);
    decode(Bytes(&own), bits, false)
}

/// Decodes a whole DIB (rows top-down); see [`decode_clip`].
pub(crate) fn decode(info: Bytes, bits: Bytes, keep_alpha: bool) -> Option<Rgba> {
    decode_clip(info, bits, keep_alpha, [0, 0, 0, 0], [0.0, 0.0, 1.0, 1.0]).map(|(img, _)| img)
}

/// The part of a decoded (top-down) image that the source rectangle `src` = `[x, y, w, h]` selects,
/// with the part of the destination `dst` that it fills; see [`clip_rect`].
pub(crate) fn clip_blit(img: &Rgba, src: [i64; 4], dst: [f64; 4]) -> Option<(Rgba, [f64; 4])> {
    let (clip, out) = clip_rect(img.w, img.h, false, src, dst)?;
    let (ow, oh) = (clip.x1 - clip.x0, clip.r1 - clip.r0);
    let mut px = Vec::with_capacity(ow.checked_mul(oh)?.checked_mul(4)?);
    for row in clip.r0..clip.r1 {
        let s = row.checked_mul(img.w)?.checked_add(clip.x0)?.checked_mul(4)?;
        px.extend_from_slice(img.px.get(s..s.checked_add(ow * 4)?)?);
    }
    Some((Rgba { w: ow, h: oh, px }, out))
}

/// One channel of a masked 16/32 bpp pixel, with the shift and scale worked out once per bitmap.
/// Channels of up to 8 bits (every common 16 bpp layout) go through a table of their values, so a
/// pixel costs no division.
#[derive(Clone)]
struct Channel {
    mask: u32,
    shift: u32,
    max: u64,
    table: [u8; 256],
}

impl Channel {
    fn new(mask: u32) -> Channel {
        let shift = if mask == 0 { 0 } else { mask.trailing_zeros() };
        let max = u64::from(mask >> shift);
        let mut table = [0u8; 256];
        if mask != 0 && max <= 255 {
            for (val, t) in table.iter_mut().enumerate().take(max as usize + 1) {
                *t = ((val as u64 * 255 + max / 2) / max) as u8;
            }
        }
        Channel { mask, shift, max, table }
    }

    /// The channel of `v` scaled to 8 bits; 0 when the mask is empty.
    fn get(&self, v: u32) -> u8 {
        if self.mask == 0 {
            return 0;
        }
        let val = u64::from((v & self.mask) >> self.shift);
        if self.max <= 255 {
            return self.table[usize::from(val as u8)];
        }
        ((val * 255 + self.max / 2) / self.max) as u8
    }
}

/// How the pixels of one DIB turn into RGBA, decided once from its header.
enum RowKind {
    /// 1, 4 or 8 bpp: `bpp` bits per index into a table of every possible index.
    Indexed { bpp: usize, table: Box<[[u8; 4]; 256]> },
    /// 24 bpp: BGR triples.
    Bgr24,
    /// 32 bpp with the default masks: BGRA quads, alpha kept or forced opaque.
    Bgra32 { keep_alpha: bool },
    /// 16 bpp, or 32 bpp with other masks.
    Masked { bpp: usize, ch: Box<[Channel; 3]>, keep_alpha: bool },
}

impl RowKind {
    fn new(hd: &Header, pal: &[u8], keep_alpha: bool) -> RowKind {
        match hd.bpp {
            1 | 4 | 8 => {
                // An index past the palette reads as black, as in `palette`.
                let mut table = Box::new([[0u8, 0, 0, 255]; 256]);
                for (i, t) in table.iter_mut().enumerate().take(1 << hd.bpp) {
                    let [r, g, b] = palette(pal, i, hd.pal_entry);
                    *t = [r, g, b, 255];
                }
                RowKind::Indexed { bpp: hd.bpp, table }
            }
            24 => RowKind::Bgr24,
            32 if hd.masks == [0xFF_0000, 0xFF00, 0xFF] => RowKind::Bgra32 { keep_alpha },
            _ => RowKind::Masked { bpp: hd.bpp, ch: Box::new(hd.masks.map(Channel::new)), keep_alpha },
        }
    }

    /// Decodes the columns `cols` of one source row `row` (all of its bytes) into `out`. `None` when
    /// the row is shorter than the columns need.
    fn decode_row(&self, row: &[u8], cols: std::ops::Range<usize>, out: &mut [[u8; 4]]) -> Option<()> {
        match self {
            RowKind::Indexed { bpp: 8, table } => {
                for (d, s) in out.iter_mut().zip(row.get(cols)?) {
                    *d = table[usize::from(*s)];
                }
            }
            RowKind::Indexed { bpp: 4, table } => {
                for (d, x) in out.iter_mut().zip(cols) {
                    let b = *row.get(x / 2)?;
                    *d = table[usize::from(if x.is_multiple_of(2) { b >> 4 } else { b & 0x0F })];
                }
            }
            RowKind::Indexed { table, .. } => {
                for (d, x) in out.iter_mut().zip(cols) {
                    let b = *row.get(x / 8)?;
                    *d = table[usize::from((b >> (7 - x % 8)) & 1)];
                }
            }
            RowKind::Bgr24 => {
                let src = row.get(cols.start.checked_mul(3)?..cols.end.checked_mul(3)?)?;
                for (d, s) in out.iter_mut().zip(src.as_chunks::<3>().0) {
                    *d = [s[2], s[1], s[0], 255];
                }
            }
            RowKind::Bgra32 { keep_alpha } => {
                let src = row.get(cols.start.checked_mul(4)?..cols.end.checked_mul(4)?)?;
                for (d, s) in out.iter_mut().zip(src.as_chunks::<4>().0) {
                    *d = [s[2], s[1], s[0], if *keep_alpha { s[3] } else { 255 }];
                }
            }
            RowKind::Masked { bpp: 16, ch, .. } => {
                let [r, g, b] = &**ch;
                let src = row.get(cols.start.checked_mul(2)?..cols.end.checked_mul(2)?)?;
                for (d, s) in out.iter_mut().zip(src.as_chunks::<2>().0) {
                    let v = u32::from(u16::from_le_bytes(*s));
                    *d = [r.get(v), g.get(v), b.get(v), 255];
                }
            }
            RowKind::Masked { ch, keep_alpha, .. } => {
                let [r, g, b] = &**ch;
                let src = row.get(cols.start.checked_mul(4)?..cols.end.checked_mul(4)?)?;
                for (d, s) in out.iter_mut().zip(src.as_chunks::<4>().0) {
                    let v = u32::from_le_bytes(*s);
                    *d = [r.get(v), g.get(v), b.get(v), if *keep_alpha { (v >> 24) as u8 } else { 255 }];
                }
            }
        }
        Some(())
    }
}

/// Palette entries are BGRX quads (`entry` 4) or BGR triples (3, core headers); an index past the
/// table reads as black rather than failing the image.
fn palette(pal: &[u8], i: usize, entry: usize) -> [u8; 3] {
    pal.get(i * entry..i * entry + 3).map_or([0, 0, 0], |c| [c[2], c[1], c[0]])
}

/// The columns `x0..x1` and top-down rows `r0..r1` of a bitmap that a clipped source rectangle covers.
struct Clip {
    x0: usize,
    x1: usize,
    r0: usize,
    r1: usize,
}

/// Clips a source rectangle `src` = `[x, y, w, h]` to a `w` x `h` bitmap and returns the covered pixels
/// with the part of the destination `dst` that they fill. `src` is in DIB pixel coordinates (`y` counted
/// from the DIB's origin, so bottom-up images count from the bottom); a non-positive source size means the
/// whole bitmap. Clipping shrinks the destination by the same ratio and shifts it by the clipped-off part,
/// so the rest of the image keeps its place. A negative destination extent is kept (the caller mirrors).
/// `None` when nothing of the bitmap is covered.
fn clip_rect(w: usize, h: usize, bottom_up: bool, src: [i64; 4], dst: [f64; 4]) -> Option<(Clip, [f64; 4])> {
    let (iw, ih) = (w as i64, h as i64);
    let [sx, sy, sw, sh] = if src[2] > 0 && src[3] > 0 { src } else { [0, 0, iw, ih] };
    // The request's top row in top-down order.
    let top = if bottom_up { ih.saturating_sub(sy).saturating_sub(sh) } else { sy };
    let (x0, x1) = (sx.max(0), sx.saturating_add(sw).min(iw));
    let (r0, r1) = (top.max(0), top.saturating_add(sh).min(ih));
    if x1 <= x0 || r1 <= r0 {
        return None;
    }
    let (kx, ky) = (dst[2] / sw as f64, dst[3] / sh as f64);
    let out = [dst[0] + (x0 - sx) as f64 * kx, dst[1] + (r0 - top) as f64 * ky, (x1 - x0) as f64 * kx, (r1 - r0) as f64 * ky];
    Some((Clip { x0: x0 as usize, x1: x1 as usize, r0: r0 as usize, r1: r1 as usize }, out))
}

/// Applies a blend to decoded pixels before they are drawn. The picture has no destination pixels, so
/// raster operations are drawn as they look over white paper: SRCAND (destination AND source) leaves
/// white source pixels out and draws the rest; SRCPAINT and SRCINVERT leave black ones out. The other
/// operations are left to [`crate::canvas::Canvas::bitmap_rop`], which has the brush they may read.
/// Constant alpha scales every pixel's alpha, after a per-pixel (premultiplied) source is made
/// straight.
pub(crate) fn prepare(img: &mut Rgba, blend: Blend) {
    match blend {
        Blend::Rop(op) => match rop::table(op) {
            rop::SRCAND => clear_where(img, [255, 255, 255]),
            rop::SRCPAINT | rop::SRCINVERT => clear_where(img, [0, 0, 0]),
            _ => {}
        },
        Blend::Key(rgb) => clear_where(img, rgb),
        Blend::Alpha { constant, per_pixel } => {
            for p in img.px.as_chunks_mut::<4>().0 {
                if per_pixel {
                    unpremultiply(p);
                }
                p[3] = (u16::from(p[3]) * u16::from(constant) / 255) as u8;
            }
        }
    }
}

/// Makes the pixels of colour `rgb` transparent: where a raster operation keeps the destination.
fn clear_where(img: &mut Rgba, rgb: [u8; 3]) {
    for p in img.px.as_chunks_mut::<4>().0 {
        if p[..3] == rgb {
            p[3] = 0;
        }
    }
}

/// AC_SRC_ALPHA sources are premultiplied; the model holds straight RGBA, so divide the colour by the
/// alpha (rounded, capped at 255). A transparent pixel keeps its colour bytes.
fn unpremultiply(p: &mut [u8; 4]) {
    let a = u32::from(p[3]);
    if a == 0 || a == 255 {
        return;
    }
    for c in &mut p[..3] {
        *c = ((u32::from(*c) * 255 + a / 2) / a).min(255) as u8;
    }
}

/// Mirrors a decoded image left-right and/or top-bottom. Rows come from the buffer as chunks, so a
/// short buffer flips only the rows it has.
pub(crate) fn flip(img: &mut Rgba, horizontal: bool, vertical: bool) {
    let (w, h) = (img.w, img.h);
    if w == 0 || h == 0 {
        return;
    }
    let row = w * 4;
    if horizontal {
        for line in img.px.chunks_exact_mut(row) {
            for x in 0..w / 2 {
                for c in 0..4 {
                    line.swap(x * 4 + c, (w - 1 - x) * 4 + c);
                }
            }
        }
    }
    if vertical {
        // Rows the buffer actually holds: a short buffer flips only those.
        let n = h.min(img.px.len() / row);
        for y in 0..n / 2 {
            swap_rows(&mut img.px, y * row, (n - 1 - y) * row, row);
        }
    }
}

/// Swaps the `len` bytes at `a` with those at `b` (`a < b`); does nothing when either is out of range.
fn swap_rows(px: &mut [u8], a: usize, b: usize, len: usize) {
    let Some((head, tail)) = px.split_at_mut_checked(b) else { return };
    if let (Some(top), Some(bottom)) = (head.get_mut(a..a.saturating_add(len)), tail.get_mut(..len)) {
        top.swap_with_slice(bottom);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_png_with_a_cut_palette_is_not_decoded() {
        use craft_png::test_support::{cut_palette_png, indexed_png};
        let whole = decode_compressed(&indexed_png(1, 1, &[10, 20, 30]).unwrap()).unwrap();
        assert_eq!(whole.px, [10, 20, 30, 128]);
        assert!(decode_compressed(&cut_palette_png(1, 1).unwrap()).is_none());
    }

    /// A 1 x 1 PNG file with a chunk `iCCP` (a profile that is not one) after its header.
    fn png_with_profile() -> (Vec<u8>, usize) {
        let mut plain = Vec::new();
        image::DynamicImage::ImageRgba8(image::RgbaImage::from_pixel(1, 1, image::Rgba([9, 8, 7, 255])))
            .write_to(&mut std::io::Cursor::new(&mut plain), image::ImageFormat::Png)
            .unwrap();
        let profile: Vec<u8> = [b"icc\0\0".as_slice(), &[0x78, 0x9c, 3, 0, 0, 0, 0, 1]].concat();
        let mut chunk = (profile.len() as u32).to_be_bytes().to_vec();
        chunk.extend_from_slice(b"iCCP");
        chunk.extend_from_slice(&profile);
        chunk.extend_from_slice(&[0; 4]);
        let at = 8 + 25;
        let mut with = plain[..at].to_vec();
        with.extend_from_slice(&chunk);
        with.extend_from_slice(&plain[at..]);
        (with, plain.len())
    }

    /// A PNG's embedded profile is not read: the file the decoders get has no `iCCP` chunk and still decodes.
    #[test]
    fn a_png_profile_is_left_out_before_the_decoders_read_it() {
        let (with, plain_len) = png_with_profile();
        let cut = without_profile(&with);
        assert_eq!(cut.len(), plain_len);
        let mut indexed = with.clone();
        let palette = b"\x00\x00\x00\x03PLTEabc0000";
        indexed.splice(33..33, palette.iter().copied());
        let filtered = without_profile(&indexed);
        assert_eq!(filtered.len(), plain_len + palette.len());
        assert_eq!(&filtered[33..33 + palette.len()], palette);
        assert!(!filtered.windows(4).any(|w| w == b"iCCP"));
        assert!(!cut.windows(4).any(|w| w == b"iCCP"));
        assert_eq!(compressed_size(&with), Some((1, 1)));
        let img = decode_compressed(&with).unwrap();
        assert_eq!((img.w, img.h, &img.px[..]), (1, 1, &[9, 8, 7, 255][..]));
        // Non-image data is rejected. A PNG without a profile is borrowed.
        assert!(image_file(b"not a png").is_none());
        assert!(matches!(without_profile(&with[..8 + 25]), std::borrow::Cow::Borrowed(_)));
    }

    /// The pipeline before `decode_clip`: decode the whole bitmap, then copy the clipped part out.
    fn decode_whole(info: Bytes, bits: Bytes, keep_alpha: bool) -> Option<Rgba> {
        let hd = Header::read(info)?;
        let pixels = hd.w.checked_mul(hd.h)?;
        if pixels == 0 || pixels > MAX_PIXELS {
            return None;
        }
        let stride = hd.w.checked_mul(hd.bpp)?.checked_add(31)? / 32 * 4;
        let data = bits.slice(0, stride.checked_mul(hd.h)?)?;
        let pal = info.slice(hd.pal_off, hd.pal_n * 4)?;
        let mut px = vec![0u8; pixels * 4];
        for y in 0..hd.h {
            let src_row = if hd.top_down { y } else { hd.h - 1 - y };
            let row = src_row * stride;
            for x in 0..hd.w {
                let p = pixel(data, row, x, &hd, pal, keep_alpha)?;
                let o = (y * hd.w + x) * 4;
                px.get_mut(o..o + 4)?.copy_from_slice(&p);
            }
        }
        Some(Rgba { w: hd.w, h: hd.h, px })
    }

    fn clip_blit_whole(img: &Rgba, bottom_up: bool, src: [i64; 4], dst: [f64; 4]) -> Option<(Rgba, [f64; 4])> {
        let (iw, ih) = (img.w as i64, img.h as i64);
        let [sx, sy, sw, sh] = if src[2] > 0 && src[3] > 0 { src } else { [0, 0, iw, ih] };
        let top = if bottom_up { ih.saturating_sub(sy).saturating_sub(sh) } else { sy };
        let (x0, x1) = (sx.max(0), sx.saturating_add(sw).min(iw));
        let (r0, r1) = (top.max(0), top.saturating_add(sh).min(ih));
        if x1 <= x0 || r1 <= r0 {
            return None;
        }
        let (kx, ky) = (dst[2] / sw as f64, dst[3] / sh as f64);
        let out = [dst[0] + (x0 - sx) as f64 * kx, dst[1] + (r0 - top) as f64 * ky, (x1 - x0) as f64 * kx, (r1 - r0) as f64 * ky];
        let (x0, x1, r0, r1) = (x0 as usize, x1 as usize, r0 as usize, r1 as usize);
        let (ow, oh) = (x1 - x0, r1 - r0);
        let mut px = Vec::with_capacity(ow * oh * 4);
        for row in r0..r1 {
            let s = (row * img.w + x0) * 4;
            px.extend_from_slice(img.px.get(s..s + ow * 4)?);
        }
        Some((Rgba { w: ow, h: oh, px }, out))
    }

    /// A BITMAPINFOHEADER DIB with a palette for indexed depths; returns (info, bits).
    fn make_dib(w: usize, h: i32, bpp: usize, seed: &mut u64) -> (Vec<u8>, Vec<u8>) {
        let mut rnd = || {
            *seed ^= *seed << 13;
            *seed ^= *seed >> 7;
            *seed ^= *seed << 17;
            *seed
        };
        let mut info = Vec::new();
        info.extend(40u32.to_le_bytes());
        info.extend((w as i32).to_le_bytes());
        info.extend(h.to_le_bytes());
        info.extend(1u16.to_le_bytes());
        info.extend((bpp as u16).to_le_bytes());
        info.extend([0u8; 24]);
        if bpp <= 8 {
            for _ in 0..(1usize << bpp) * 4 {
                info.push(rnd() as u8);
            }
        }
        let stride = (w * bpp).div_ceil(32) * 4;
        let bits = (0..stride * h.unsigned_abs() as usize).map(|_| rnd() as u8).collect();
        (info, bits)
    }

    /// The per-pixel decoder `decode_clip` used before the depth was chosen once per bitmap. Kept as
    /// the reference the fast decoder must match byte for byte.
    fn pixel(data: &[u8], row: usize, x: usize, hd: &Header, pal: &[u8], keep_alpha: bool) -> Option<[u8; 4]> {
        let [m_r, m_g, m_b] = hd.masks;
        let [r, g, b] = match hd.bpp {
            1 => {
                let b = *data.get(row + x / 8)?;
                palette(pal, usize::from((b >> (7 - x % 8)) & 1), 4)
            }
            4 => {
                let b = *data.get(row + x / 2)?;
                palette(pal, usize::from(if x.is_multiple_of(2) { b >> 4 } else { b & 0x0F }), 4)
            }
            8 => palette(pal, usize::from(*data.get(row + x)?), 4),
            24 => {
                let [b, g, r] = data.get(row + x * 3..row + x * 3 + 3)?.try_into().ok()?;
                [r, g, b]
            }
            16 => {
                let o = row + x * 2;
                let v = u32::from(u16::from_le_bytes(data.get(o..o + 2)?.try_into().ok()?));
                [field(v, m_r), field(v, m_g), field(v, m_b)]
            }
            _ => {
                let o = row + x * 4;
                let v = u32::from_le_bytes(data.get(o..o + 4)?.try_into().ok()?);
                let a = if keep_alpha { (v >> 24) as u8 } else { 255 };
                return Some([field(v, m_r), field(v, m_g), field(v, m_b), a]);
            }
        };
        Some([r, g, b, 255])
    }

    /// Extracts one channel from a masked pixel value and scales it to 8 bits.
    fn field(v: u32, mask: u32) -> u8 {
        if mask == 0 {
            return 0;
        }
        let shift = mask.trailing_zeros();
        let max = u64::from(mask >> shift);
        let val = u64::from((v & mask) >> shift);
        ((val * 255 + max / 2) / max) as u8
    }

    /// `decode_clip` as it was: the same clip, then `pixel` for every output pixel.
    fn decode_clip_reference(info: Bytes, bits: Bytes, keep_alpha: bool, src: [i64; 4], dst: [f64; 4]) -> Option<(Rgba, [f64; 4])> {
        let hd = Header::read(info)?;
        let pixels = hd.w.checked_mul(hd.h)?;
        if pixels == 0 || pixels > MAX_PIXELS {
            return None;
        }
        let stride = hd.w.checked_mul(hd.bpp)?.checked_add(31)? / 32 * 4;
        let data = bits.slice(0, stride.checked_mul(hd.h)?)?;
        let pal = info.slice(hd.pal_off, hd.pal_n * 4)?;
        let (clip, out) = clip_rect(hd.w, hd.h, !hd.top_down, src, dst)?;
        let (ow, oh) = (clip.x1 - clip.x0, clip.r1 - clip.r0);
        let mut px = vec![0u8; ow.checked_mul(oh)?.checked_mul(4)?];
        for (y, line) in (clip.r0..clip.r1).zip(px.chunks_exact_mut(ow * 4)) {
            let src_row = if hd.top_down { y } else { hd.h - 1 - y };
            let row = src_row * stride;
            for (x, dst_px) in (clip.x0..clip.x1).zip(line.as_chunks_mut::<4>().0) {
                *dst_px = pixel(data, row, x, &hd, pal, keep_alpha)?;
            }
        }
        Some((Rgba { w: ow, h: oh, px }, out))
    }

    /// A DIB with chosen header fields: `masks` makes it BI_BITFIELDS (inline after a 40 byte
    /// header, or inside a larger header), `clr_used` limits the palette, and the palette, when the
    /// depth is indexed, has `pal_entries` entries (fewer than the depth names reads as black).
    fn make_dib_with(
        w: usize,
        h: i32,
        bpp: usize,
        masks: Option<([u32; 3], usize)>,
        clr_used: u32,
        pal_entries: usize,
        seed: &mut u64,
    ) -> (Vec<u8>, Vec<u8>) {
        let mut rnd = || {
            *seed ^= *seed << 13;
            *seed ^= *seed >> 7;
            *seed ^= *seed << 17;
            *seed
        };
        let size = masks.map_or(40, |(_, s)| s);
        let mut info = Vec::new();
        info.extend((size as u32).to_le_bytes());
        info.extend((w as i32).to_le_bytes());
        info.extend(h.to_le_bytes());
        info.extend(1u16.to_le_bytes());
        info.extend((bpp as u16).to_le_bytes());
        info.extend(if masks.is_some() { 3u32 } else { 0 }.to_le_bytes());
        info.extend([0u8; 12]);
        info.extend(clr_used.to_le_bytes());
        info.extend([0u8; 4]);
        info.resize(size.max(40), 0);
        if let Some((m, _)) = masks {
            for (i, v) in m.iter().enumerate() {
                let at = 40 + i * 4;
                if size == 40 {
                    info.extend(v.to_le_bytes());
                } else if let Some(dst) = info.get_mut(at..at + 4) {
                    dst.copy_from_slice(&v.to_le_bytes());
                }
            }
        }
        for _ in 0..pal_entries * 4 {
            info.push(rnd() as u8);
        }
        let stride = (w * bpp).div_ceil(32) * 4;
        let bits = (0..stride * h.unsigned_abs() as usize).map(|_| rnd() as u8).collect();
        (info, bits)
    }

    fn assert_same(info: &[u8], bits: &[u8], what: &str) {
        for keep_alpha in [false, true] {
            for src in [[0, 0, 0, 0], [3, 1, 20, 3], [-4, -4, 100, 100], [36, 4, 5, 5], [1, 0, 1, 5], [8, 2, 17, 2], [0, 3, 37, 1]] {
                let dst = [1.0, 2.0, 30.0, 40.0];
                let old = decode_clip_reference(Bytes(info), Bytes(bits), keep_alpha, src, dst);
                let new = decode_clip(Bytes(info), Bytes(bits), keep_alpha, src, dst);
                match (old, new) {
                    (None, None) => {}
                    (Some((a, ad)), Some((b, bd))) => {
                        assert_eq!((a.w, a.h, &a.px), (b.w, b.h, &b.px), "{what} alpha={keep_alpha} {src:?}");
                        assert_eq!(ad.map(f64::to_bits), bd.map(f64::to_bits), "{what} alpha={keep_alpha} {src:?}");
                    }
                    _ => panic!("old and new disagree on None: {what} alpha={keep_alpha} {src:?}"),
                }
            }
        }
    }

    #[test]
    fn decode_clip_matches_the_per_pixel_reference_at_every_depth_palette_and_mask() {
        let mut seed = 0x9E37_79B9_7F4A_7C15u64;
        // Widths that leave padding bits in the row, so a row's last byte is only partly used.
        for w in [1, 9, 37] {
            for h in [6, -6] {
                for bpp in [1usize, 4, 8] {
                    let n = 1usize << bpp;
                    // Full palette, clrUsed shorter than the depth (the rest reads black), a
                    // palette cut short of what clrUsed names, and none at all.
                    for (clr_used, entries) in [(0, n), (3, 3), (n as u32 + 50, n), (0, 1), (0, 0)] {
                        let (info, bits) = make_dib_with(w, h, bpp, None, clr_used, entries, &mut seed);
                        assert_same(&info, &bits, &format!("{bpp} bpp w={w} h={h} clrUsed={clr_used} palette={entries}"));
                    }
                }
                let (info, bits) = make_dib_with(w, h, 24, None, 0, 0, &mut seed);
                assert_same(&info, &bits, &format!("24 bpp w={w} h={h}"));
                // A colour table on a deep DIB is carried but unused.
                let (info, bits) = make_dib_with(w, h, 24, None, 5, 5, &mut seed);
                assert_same(&info, &bits, &format!("24 bpp with palette w={w} h={h}"));
                // Masks on depths that ignore them still move the palette and the bits.
                for bpp in [1usize, 8, 24] {
                    let n = if bpp == 24 { 0 } else { 1 << bpp };
                    let (info, bits) = make_dib_with(w, h, bpp, Some(([0xF800, 0x07E0, 0x001F], 40)), 0, n, &mut seed);
                    assert_same(&info, &bits, &format!("{bpp} bpp with masks w={w} h={h}"));
                }
                let masks16: [Option<[u32; 3]>; 5] = [
                    None,
                    Some([0xF800, 0x07E0, 0x001F]),
                    Some([0x7C00, 0x03E0, 0x001F]),
                    Some([0x0F00, 0x00F0, 0x000F]),
                    Some([0xF800, 0x0000, 0x001F]),
                ];
                let masks32: [Option<[u32; 3]>; 6] = [
                    None,
                    Some([0xFF_0000, 0xFF00, 0xFF]),
                    Some([0xFF, 0xFF00, 0xFF_0000]),
                    Some([0x3FF0_0000, 0x000F_FC00, 0x0000_03FF]),
                    Some([0xFFFF_FFFF, 0x0000_FF00, 0]),
                    Some([0x00FF_FF00, 0x00FF_FF00, 0x0000_00FF]),
                ];
                for (bpp, sets) in [(16usize, masks16.as_slice()), (32, masks32.as_slice())] {
                    for m in sets {
                        // 40: the masks follow the header; 56 and 108: they are inside it.
                        for hsize in [40usize, 56, 108] {
                            let inline = m.map(|m| (m, hsize));
                            let (info, bits) = make_dib_with(w, h, bpp, inline, 0, 0, &mut seed);
                            assert_same(&info, &bits, &format!("{bpp} bpp masks={m:x?} header={hsize} w={w} h={h}"));
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn decode_clip_matches_decode_then_clip_blit() {
        let mut seed = 0x2545_F491_4F6C_DD1Du64;
        let mut cases = 0;
        for bpp in [1, 4, 8, 16, 24, 32] {
            for h in [5, -5, 1, -1] {
                let w = 7;
                let (info, bits) = make_dib(w, h, bpp, &mut seed);
                for keep_alpha in [false, true] {
                    // Source x/y from outside the bitmap on both sides; sizes include zero and negative.
                    for sx in [-9, -2, 0, 3, 6, 8, 20] {
                        for sy in [-9, -2, 0, 2, 4, 5, 20] {
                            for (sw, sh) in [(0, 0), (-3, 4), (4, -2), (1, 1), (3, 2), (7, 5), (30, 30), (2, 9)] {
                                let src = [sx, sy, sw, sh];
                                let dst = [10.0, 20.0, 70.0, 50.0];
                                let old = decode_whole(Bytes(&info), Bytes(&bits), keep_alpha).and_then(|img| clip_blit_whole(&img, h > 0, src, dst));
                                let new = decode_clip(Bytes(&info), Bytes(&bits), keep_alpha, src, dst);
                                match (old, new) {
                                    (None, None) => {}
                                    (Some((a, ad)), Some((b, bd))) => {
                                        assert_eq!((a.w, a.h, &a.px), (b.w, b.h, &b.px), "{bpp} bpp h={h} {src:?}");
                                        assert_eq!(ad.map(f64::to_bits), bd.map(f64::to_bits), "{bpp} bpp h={h} {src:?}");
                                    }
                                    _ => panic!("old and new disagree on None: {bpp} bpp h={h} {src:?}"),
                                }
                                cases += 1;
                            }
                        }
                    }
                }
            }
        }
        assert!(cases > 10_000);
    }
}
