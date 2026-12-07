//! ProRes frame decoding.

use crate::prores::bits::Reader;
use crate::prores::dct::idct8x8;
use crate::prores::header::{FrameHeader, PictureHeader, row_slice_widths};
use crate::prores::tables::{
    DC_CB, DC_CTX_INIT, FIRST_DC_CB, LEVEL_CB, LEVEL_CTX_INIT, RUN_CB, RUN_CTX_INIT, SCAN_INTERLACED, SCAN_PROGRESSIVE, qscale,
};
use crate::prores::{AlphaType, ChromaFormat, Error, Frame, Interlace, Result};

/// Maximum aggregate decoded plane storage for one ProRes frame (300 MiB; 8K ProRes 4444 with alpha is ~265 MiB).
const MAX_FRAME_BYTES: usize = 300 * 1024 * 1024;

/// Resource limits for decoding one ProRes frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DecodeLimits {
    /// Maximum frame width × height. Checked before any plane allocation.
    pub max_pixels: u64,
    /// Maximum aggregate output plane storage in bytes.
    pub max_frame_bytes: usize,
}

impl Default for DecodeLimits {
    fn default() -> Self {
        Self { max_pixels: u64::MAX, max_frame_bytes: MAX_FRAME_BYTES }
    }
}

/// Decoder options.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DecodeOptions {
    /// Output bit depth (8..=16). `None`: 10 for 4:2:2, 12 for 4:4:4 (the precision ProRes
    /// codes each format at).
    pub bit_depth: Option<u8>,
    /// Decode slices in parallel (requires the `threads` feature).
    pub threads: bool,
}

impl Default for DecodeOptions {
    fn default() -> Self {
        DecodeOptions { bit_depth: None, threads: true }
    }
}

/// Parse only the frame header (cheap; for probing geometry and format).
pub fn probe(data: &[u8]) -> Result<FrameHeader> {
    FrameHeader::parse(data).map(|(h, _, _)| h)
}

/// Decode one ProRes frame (the contents of one QuickTime sample) with default options.
pub fn decode_frame(data: &[u8]) -> Result<Frame> {
    decode_frame_with(data, &DecodeOptions::default())
}

/// Maps IDCT output (12-bit-domain signed samples) to the output bit depth.
#[derive(Clone, Copy)]
struct OutConv {
    scale: f32,
    bias: f32,
    min: i32,
    max: i32,
}

impl OutConv {
    fn new(depth: u8) -> OutConv {
        // The IDCT produces `f`, where the 12-bit sample is `f + 2048`.
        let scale = (2f32).powi(depth as i32 - 12);
        // Samples are clipped away from the extremes: the four lowest and highest codes are
        // excluded at 10 bits and above (0..=3 and 1020..=1023 are the SDI timing-reference codes
        // at 10 bits; the same margin is kept at 12 bits, matching common decoders), and the
        // single lowest/highest code at 8 and 9 bits.
        let reserved = if depth >= 10 { 4 } else { 1 };
        OutConv { scale, bias: (1u32 << (depth - 1)) as f32 + 0.5, min: reserved, max: (1i32 << depth) - 1 - reserved }
    }
    #[inline(always)]
    fn conv(&self, v: f32) -> u16 {
        // Truncation equals floor here: negative values clamp to `min` (> 0) either way.
        ((v * self.scale + self.bias) as i32).clamp(self.min, self.max) as u16
    }
}

struct Ctx {
    width: usize,
    cwidth: usize,
    chroma444: bool,
    qmat_luma: [u8; 64],
    qmat_chroma: [u8; 64],
    scan: &'static [u8; 64],
    alpha: AlphaType,
    conv: OutConv,
    depth: u8,
}

/// Output rows belonging to one macroblock row of every coded picture.
struct Band<'a> {
    y: &'a mut [u16],
    cb: &'a mut [u16],
    cr: &'a mut [u16],
    a: Option<&'a mut [u16]>,
    rows: usize,
}

struct Picture {
    /// Line parity within the frame (0 = even lines) for field pictures.
    parity: usize,
    /// Byte ranges of each slice, row-major.
    slices: Vec<(usize, usize)>,
}

struct Scratch {
    coeffs: Vec<[f32; 64]>,
    alpha: Vec<u16>,
}

impl Scratch {
    fn new() -> Scratch {
        Scratch { coeffs: vec![[0f32; 64]; 32], alpha: vec![0; 16 * 128] }
    }
}

/// Decode one ProRes frame.
pub fn decode_frame_with(data: &[u8], opts: &DecodeOptions) -> Result<Frame> {
    decode_frame_with_limits(data, opts, &DecodeLimits::default())
}

/// Decode one ProRes frame with explicit geometry and aggregate-memory limits.
pub fn decode_frame_with_limits(data: &[u8], opts: &DecodeOptions, limits: &DecodeLimits) -> Result<Frame> {
    let mut f = Frame::new(0, 0, ChromaFormat::Yuv422, 10, false)?;
    decode_frame_into_with_limits(data, opts, limits, &mut f)?;
    Ok(f)
}

/// Decode one ProRes frame into `out`, reusing its plane allocations (the fastest way to decode
/// a sequence). On error the contents of `out` are unspecified.
pub fn decode_frame_into(data: &[u8], opts: &DecodeOptions, out: &mut Frame) -> Result<()> {
    decode_frame_into_with_limits(data, opts, &DecodeLimits::default(), out)
}

/// Decode one ProRes frame into `out` under explicit resource limits.
pub fn decode_frame_into_with_limits(data: &[u8], opts: &DecodeOptions, limits: &DecodeLimits, out: &mut Frame) -> Result<()> {
    let (hdr, mut off, frame_size) = FrameHeader::parse(data)?;
    if u64::from(hdr.width) * u64::from(hdr.height) > limits.max_pixels {
        return Err(Error::Unsupported("frame size"));
    }
    let data = &data[..frame_size];
    let depth = opts.bit_depth.unwrap_or(match hdr.chroma {
        ChromaFormat::Yuv422 => 10,
        ChromaFormat::Yuv444 => 12,
    });
    if !(8..=16).contains(&depth) {
        return Err(Error::Unsupported("output bit depth"));
    }
    let width = hdr.width as usize;
    let height = hdr.height as usize;
    let cwidth = hdr.chroma.chroma_width(hdr.width as u32) as usize;
    let luma = width.checked_mul(height).ok_or(Error::Invalid("frame dimensions overflow"))?;
    let chroma = cwidth.checked_mul(height).ok_or(Error::Invalid("chroma dimensions overflow"))?;
    let samples = luma
        .checked_add(chroma.checked_mul(2).ok_or(Error::Invalid("chroma plane count overflows"))?)
        .and_then(|n| if hdr.alpha == AlphaType::None { Some(n) } else { n.checked_add(luma) })
        .ok_or(Error::Invalid("frame plane count overflows"))?;
    if samples.checked_mul(std::mem::size_of::<u16>()).is_none_or(|n| n > limits.max_frame_bytes) {
        return Err(Error::Invalid("frame dimensions exceed the decoder memory limit"));
    }
    let interlaced = hdr.interlace != Interlace::Progressive;
    let mb_width = width.div_ceil(16);
    let mb_height = if interlaced { height.div_ceil(32) } else { height.div_ceil(16) };

    let npics = if interlaced { 2 } else { 1 };
    let mut pics = Vec::with_capacity(npics);
    for p in 0..npics {
        let ph = PictureHeader::parse(data.get(off..).ok_or(Error::Truncated)?)?;
        let pic_end = off.checked_add(ph.picture_size).ok_or(Error::Truncated)?;
        if pic_end > data.len() || ph.picture_size < ph.header_size {
            return Err(Error::Truncated);
        }
        let widths = row_slice_widths(mb_width, ph.log2_slice_mbs);
        let nslices = widths.len() * mb_height;
        if ph.num_slices != 0 && ph.num_slices != nslices {
            return Err(Error::Invalid("slice count does not match frame geometry"));
        }
        let table = off + ph.header_size;
        let mut pos = table + 2 * nslices;
        if pos > pic_end {
            return Err(Error::Truncated);
        }
        let mut slices = Vec::with_capacity(nslices);
        for i in 0..nslices {
            let sz = u16::from_be_bytes([data[table + 2 * i], data[table + 2 * i + 1]]) as usize;
            // Every slice carries at least its 6-byte header.
            if sz < 6 || pos + sz > pic_end {
                return Err(Error::Truncated);
            }
            slices.push((pos, sz));
            pos += sz;
        }
        let parity = match (hdr.interlace, p) {
            (Interlace::BottomFieldFirst, 0) | (Interlace::TopFieldFirst, 1) => 1,
            _ => 0,
        };
        pics.push((Picture { parity, slices }, widths));
        off = pic_end;
    }

    let ctx = Ctx {
        width,
        cwidth,
        chroma444: hdr.chroma == ChromaFormat::Yuv444,
        qmat_luma: hdr.qmat_luma,
        qmat_chroma: hdr.qmat_chroma,
        scan: if interlaced { &SCAN_INTERLACED } else { &SCAN_PROGRESSIVE },
        alpha: hdr.alpha,
        conv: OutConv::new(depth),
        depth,
    };

    let take = |v: &mut Vec<u16>, n: usize| {
        let mut v = std::mem::take(v);
        v.resize(n, 0);
        v
    };
    let mut y = take(&mut out.y, width * height);
    let mut cb = take(&mut out.cb, cwidth * height);
    let mut cr = take(&mut out.cr, cwidth * height);
    let mut alpha = match (hdr.alpha, out.alpha.take()) {
        (AlphaType::None, _) => None,
        (_, a) => Some(take(&mut a.unwrap_or_default(), width * height)),
    };

    let band_h = if interlaced { 32 } else { 16 };
    let mut bands: Vec<Band> = Vec::with_capacity(mb_height);
    {
        let mut yc = y.chunks_mut(band_h * width);
        let mut cbc = cb.chunks_mut(band_h * cwidth);
        let mut crc = cr.chunks_mut(band_h * cwidth);
        let mut ac = alpha.as_mut().map(|a| a.chunks_mut(band_h * width));
        while let (Some(y), Some(cb), Some(cr)) = (yc.next(), cbc.next(), crc.next()) {
            let rows = y.len() / width;
            let a = ac.as_mut().and_then(|it| it.next());
            bands.push(Band { y, cb, cr, a, rows });
        }
    }

    let step = if interlaced { 2 } else { 1 };
    let run_band = |(row, band): (usize, &mut Band), scratch: &mut Scratch| -> Result<()> {
        for (pi, (pic, widths)) in pics.iter().enumerate() {
            let mut mb_x = 0;
            for (k, &w) in widths.iter().enumerate() {
                let si = row * widths.len() + k;
                let (start, len) = pic.slices[si];
                decode_slice(&ctx, &data[start..start + len], mb_x, w, band, Lines { step, parity: pic.parity }, scratch)
                    .map_err(|_| Error::Slice { picture: pi, slice: si })?;
                mb_x += w;
            }
        }
        Ok(())
    };

    #[cfg(feature = "threads")]
    if opts.threads {
        use rayon::prelude::*;
        bands.par_iter_mut().enumerate().try_for_each_init(Scratch::new, |s, b| run_band(b, s))?;
    } else {
        let mut s = Scratch::new();
        bands.iter_mut().enumerate().try_for_each(|b| run_band(b, &mut s))?;
    }
    #[cfg(not(feature = "threads"))]
    {
        let mut s = Scratch::new();
        bands.iter_mut().enumerate().try_for_each(|b| run_band(b, &mut s))?;
    }
    drop(bands);

    *out = Frame {
        width: hdr.width as u32,
        height: hdr.height as u32,
        chroma: hdr.chroma,
        bit_depth: depth,
        y,
        cb,
        cr,
        alpha,
        interlace: hdr.interlace,
        color: hdr.color,
        aspect_ratio: hdr.aspect_ratio,
        frame_rate_code: hdr.frame_rate_code,
    };
    Ok(())
}

#[inline]
fn be16(d: &[u8], i: usize) -> usize {
    u16::from_be_bytes([d[i], d[i + 1]]) as usize
}

/// Dequantisation factors (matrix × scale) for a slice.
fn qfactors(qmat: &[u8; 64], qs: u32) -> [f32; 64] {
    let mut q = [0f32; 64];
    for i in 0..64 {
        q[i] = (qmat[i] as u32 * qs) as f32;
    }
    q
}

fn slice_quantiser(index: u8) -> std::result::Result<u32, ()> {
    if !(1..=224).contains(&index) {
        return Err(());
    }
    Ok(qscale(index))
}

/// Line stepping of the picture inside its frame: `step` is 2 for field pictures, `parity` the first line.
#[derive(Clone, Copy)]
struct Lines {
    step: usize,
    parity: usize,
}

fn decode_slice(ctx: &Ctx, d: &[u8], mb_x: usize, mbs: usize, band: &mut Band, il: Lines, s: &mut Scratch) -> std::result::Result<(), ()> {
    let Lines { step, parity } = il;
    if d.len() < 6 {
        return Err(());
    }
    let hsize = (d[0] >> 3) as usize;
    let has_alpha = ctx.alpha != AlphaType::None;
    if hsize < if has_alpha { 8 } else { 6 } || hsize > d.len() {
        return Err(());
    }
    let qs = slice_quantiser(d[1])?;
    let ysize = be16(d, 2);
    let cbsize = be16(d, 4);
    let body = d.len() - hsize;
    let crsize = if has_alpha { be16(d, 6) } else { body.checked_sub(ysize + cbsize).ok_or(())? };
    if ysize + cbsize + crsize > body {
        return Err(());
    }
    let mut p = hsize;
    let ydata = &d[p..p + ysize];
    p += ysize;
    let cbdata = &d[p..p + cbsize];
    p += cbsize;
    let crdata = &d[p..p + crsize];
    p += crsize;
    let adata = &d[p..];

    let log2_mbs = mbs.trailing_zeros();
    let x0 = mb_x * 16;

    // Luma
    let ql = qfactors(&ctx.qmat_luma, qs);
    let nb = 4 * mbs;
    decode_component(ydata, log2_mbs + 2, ctx.scan, &ql, &mut s.coeffs[..nb])?;
    for (b, blk) in s.coeffs[..nb].iter_mut().enumerate() {
        idct8x8(blk);
        let (mb, i) = (b >> 2, b & 3);
        put_block(blk, band.y, ctx.width, (x0 + mb * 16 + (i & 1) * 8, (i >> 1) * 8), band.rows, il, ctx.conv);
    }

    // Chroma
    let qc = qfactors(&ctx.qmat_chroma, qs);
    let (cnb, clog2) = if ctx.chroma444 { (4 * mbs, log2_mbs + 2) } else { (2 * mbs, log2_mbs + 1) };
    for (data, plane) in [(cbdata, &mut *band.cb), (crdata, &mut *band.cr)] {
        decode_component(data, clog2, ctx.scan, &qc, &mut s.coeffs[..cnb])?;
        for (b, blk) in s.coeffs[..cnb].iter_mut().enumerate() {
            idct8x8(blk);
            let (bx, by) = if ctx.chroma444 {
                // 4:4:4 chroma blocks run down each 8-wide column pair: TL, BL, TR, BR.
                let (mb, i) = (b >> 2, b & 3);
                (x0 + mb * 16 + (i >> 1) * 8, (i & 1) * 8)
            } else {
                let (mb, i) = (b >> 1, b & 1);
                (mb_x * 8 + mb * 8, i * 8)
            };
            put_block(blk, plane, ctx.cwidth, (bx, by), band.rows, il, ctx.conv);
        }
    }

    // Alpha
    if let Some(a) = band.a.as_deref_mut() {
        let w = mbs * 16;
        let buf = &mut s.alpha[..w * 16];
        // RDD 36:2022 §5.3 (slice syntax) codes `16 * slice_size_in_mb * sliceVerticalSize` alpha
        // values, where `sliceVerticalSize` is 16 except in the last macroblock row, which stops
        // at the picture's last line (§7.5.2: the array "does not include alpha values for the
        // excess row(s) of pixels at the bottom"). So the count this slice must supply is its
        // lines inside the picture, not always 16: Apple-encoded files carry 8 lines of alpha in
        // the last row of a 1080-line picture.
        let lines = band.rows.saturating_sub(parity).div_ceil(step).min(16);
        decode_alpha(adata, ctx.alpha, buf, w * lines)?;
        let depth = ctx.depth as u32;
        let conv = |v: u16| -> u16 {
            let v = v as u32;
            (match ctx.alpha {
                AlphaType::Bits8 => {
                    if depth >= 8 {
                        let r = (v << (depth - 8)) | (v >> (16 - depth).min(8));
                        r & ((1 << depth) - 1)
                    } else {
                        v
                    }
                }
                _ => v >> (16 - depth),
            }) as u16
        };
        for py in 0..lines {
            let line = py * step + parity;
            let row = &mut a[line * ctx.width..(line + 1) * ctx.width];
            let xe = (x0 + w).min(ctx.width);
            if x0 >= xe {
                continue;
            }
            for (o, &v) in row[x0..xe].iter_mut().zip(&buf[py * w..py * w + (xe - x0)]) {
                *o = conv(v);
            }
        }
    }
    Ok(())
}

#[inline]
fn to_signed(code: u32) -> i64 {
    let c = code as i64;
    (c >> 1) ^ -(c & 1)
}

/// Entropy-decode and dequantise one slice component into `blocks` (raster-order coefficients).
fn decode_component(data: &[u8], log2_blocks: u32, scan: &[u8; 64], q: &[f32; 64], blocks: &mut [[f32; 64]]) -> std::result::Result<(), ()> {
    for b in blocks.iter_mut() {
        *b = [0f32; 64];
    }
    let n = blocks.len();
    let mut r = Reader::new(data);

    // DC coefficients
    let code = r.read_cw(FIRST_DC_CB).ok_or(())?;
    let mut dc = to_signed(code);
    blocks[0][0] = dc as f32 * q[0];
    let mut code = DC_CTX_INIT;
    let mut sign = 0i64;
    for blk in blocks.iter_mut().skip(1) {
        code = r.read_cw(DC_CB[code.min(6) as usize]).ok_or(())?;
        if code == 0 {
            sign = 0;
        } else {
            sign ^= -((code & 1) as i64);
        }
        let mag = (code as i64 + 1) >> 1;
        dc = (dc + ((mag ^ sign) - sign)).clamp(-(1 << 24), 1 << 24);
        blk[0] = dc as f32 * q[0];
    }

    // AC coefficients, interleaved across blocks: position = scan_index * n + block
    let mask = n - 1;
    let total = 64 * n;
    let mut pos = mask;
    let mut run_ctx = RUN_CTX_INIT;
    let mut lev_ctx = LEVEL_CTX_INIT;
    while !r.only_padding_left() {
        let run = r.read_cw(RUN_CB[run_ctx.min(15) as usize]).ok_or(())?;
        run_ctx = run;
        pos += run as usize + 1;
        if pos >= total {
            return Err(());
        }
        let lev = r.read_cw(LEVEL_CB[lev_ctx.min(9) as usize]).ok_or(())?.saturating_add(1);
        lev_ctx = lev;
        let neg = r.read_bit();
        let i = scan[pos >> log2_blocks] as usize;
        let v = lev as f32 * q[i];
        blocks[pos & mask][i] = if neg { -v } else { v };
    }
    if r.overrun() {
        return Err(());
    }
    Ok(())
}

/// Decode a slice's alpha plane (raster order) into `out` (native 8- or 16-bit values).
///
/// `out` holds the slice's full 16 lines; `required` is the number of leading values the stream
/// must supply (RDD 36's `numAlphaValues`: the slice's lines inside the picture). The data has to
/// reach `required` and every run has to fit in `out`. A run may pass `required`, because some
/// encoders (FFmpeg's `prores_ks`) code all 16 lines of a last macroblock row; the excess lines
/// are ignored by the caller.
fn decode_alpha(data: &[u8], ty: AlphaType, out: &mut [u16], required: usize) -> std::result::Result<(), ()> {
    if data.is_empty() || required == 0 || required > out.len() {
        return Err(());
    }
    let bits = if ty == AlphaType::Bits16 { 16 } else { 8 };
    let short_bits = if bits == 16 { 7 } else { 4 };
    let mask: u32 = (1 << bits) - 1;
    let mut r = Reader::new(data);
    let mut val: u32 = mask;
    let n = out.len();
    let mut idx = 0;
    loop {
        if r.bits_left() < 1 {
            return Err(());
        }
        let full = r.read_bit();
        let delta_bits = if full { bits } else { short_bits };
        if r.bits_left() < delta_bits as isize {
            return Err(());
        }
        let d = if full {
            r.read(bits)
        } else {
            let c = r.read(short_bits);
            let m = (c + 2) >> 1;
            if c & 1 == 1 { m.wrapping_neg() } else { m }
        };
        val = val.wrapping_add(d) & mask;
        out[idx] = val as u16;
        idx += 1;

        // FFmpeg's prores_ks may end after the last difference. Reading a run here
        // would mistake byte-alignment padding for another run or reject exact EOF.
        if idx >= required {
            break;
        }
        if r.bits_left() < 1 {
            return Err(());
        }
        if r.read_bit() {
            continue;
        }
        if r.bits_left() < 4 {
            return Err(());
        }
        let short_run = r.read(4) as usize;
        let run = if short_run == 0 {
            if r.bits_left() < 11 {
                return Err(());
            }
            let long_run = r.read(11) as usize;
            if long_run < 16 {
                return Err(());
            }
            long_run
        } else {
            short_run
        };
        if run == 0 || run > n - idx {
            return Err(());
        }
        out[idx..idx + run].fill(val as u16);
        idx += run;
        if idx >= required {
            break;
        }
    }
    if r.bits_left() < -64 {
        return Err(());
    }
    Ok(())
}

#[inline]
fn put_block(f: &[f32; 64], plane: &mut [u16], stride: usize, (x0, y0): (usize, usize), rows: usize, il: Lines, conv: OutConv) {
    let Lines { step, parity } = il;
    if x0 >= stride {
        return;
    }

    let xn = (stride - x0).min(8);
    if xn == 8 && (y0 + 7) * step + parity < rows {
        for yy in 0..8 {
            let o = ((y0 + yy) * step + parity) * stride + x0;
            let (Some(row), Some(src)) = (plane.get_mut(o..).and_then(|p| p.first_chunk_mut::<8>()), f.as_chunks::<8>().0.get(yy)) else {
                return;
            };
            for x in 0..8 {
                row[x] = conv.conv(src[x]);
            }
        }
        return;
    }
    for yy in 0..8 {
        let line = (y0 + yy) * step + parity;
        if line >= rows {
            break;
        }
        let row = &mut plane[line * stride + x0..line * stride + x0 + xn];
        let src = &f[yy * 8..yy * 8 + xn];
        for (o, &v) in row.iter_mut().zip(src) {
            *o = conv.conv(v);
        }
    }
}

#[cfg(test)]
mod alpha_decode_tests {
    use super::*;
    use crate::prores::bits::{Sink, Writer};
    use crate::prores::encode::encode_alpha;
    use crate::prores::{Encoder, EncoderConfig, Profile};

    #[test]
    fn custom_limits_preserve_large_4444_geometry_before_allocating() {
        let hdr = FrameHeader {
            header_size: 20,
            bitstream_version: 1,
            encoder_id: *b"test",
            width: 8192,
            height: 8192,
            chroma: ChromaFormat::Yuv444,
            interlace: Interlace::Progressive,
            aspect_ratio: 0,
            frame_rate_code: 0,
            color: crate::prores::ColorInfo::default(),
            alpha: AlphaType::Bits16,
            qmat_luma: [4; 64],
            qmat_chroma: [4; 64],
            luma_matrix_present: false,
            chroma_matrix_present: false,
        };
        let header = hdr.write();
        let frame_size = 8 + header.len();
        let mut data = Vec::with_capacity(frame_size);
        data.extend_from_slice(&(frame_size as u32).to_be_bytes());
        data.extend_from_slice(&crate::prores::header::FRAME_ID);
        data.extend_from_slice(&header);

        let defaults = DecodeLimits { max_pixels: 8192 * 8192, ..DecodeLimits::default() };
        assert!(matches!(
            decode_frame_with_limits(&data, &DecodeOptions::default(), &defaults),
            Err(Error::Invalid("frame dimensions exceed the decoder memory limit"))
        ));

        let soundcraft = DecodeLimits { max_pixels: 8192 * 8192, max_frame_bytes: 512 * 1024 * 1024 };
        assert!(matches!(decode_frame_with_limits(&data, &DecodeOptions::default(), &soundcraft), Err(Error::Truncated)));
        let too_few_pixels = DecodeLimits { max_pixels: 8192 * 8192 - 1, ..soundcraft };
        assert!(matches!(decode_frame_with_limits(&data, &DecodeOptions::default(), &too_few_pixels), Err(Error::Unsupported("frame size"))));
    }

    #[test]
    fn alpha_decoder_accepts_a_terminal_difference_without_a_run() {
        for (ty, bits, short_bits) in [(AlphaType::Bits8, 8, 4), (AlphaType::Bits16, 16, 7)] {
            for full in [false, true] {
                for count in [1, 9] {
                    let mut encoded = Writer::new();
                    for index in 0..count {
                        encoded.put(u32::from(full), 1);
                        // Both difference forms add one, wrapping from the initial maximum.
                        encoded.put(u32::from(full), if full { bits } else { short_bits });
                        if index + 1 < count {
                            encoded.put(1, 1);
                        }
                    }
                    let mut data = encoded.finish();
                    for padding in [0, 2] {
                        data.resize(data.len() + padding, 0);
                        let mut out = vec![0; count];
                        assert!(decode_alpha(&data, ty, &mut out, count).is_ok(), "{ty:?}, full={full}, count={count}, padding={padding}");
                        assert_eq!(out, (0..count as u16).collect::<Vec<_>>());
                    }
                }
            }
        }
    }

    #[test]
    fn alpha_decoder_requires_complete_bounded_runs() {
        let mut out = [0u16; 2];
        assert!(decode_alpha(&[], AlphaType::Bits16, &mut out, 2).is_err());

        // A complete difference still needs a run flag while output values remain.
        assert!(decode_alpha(&[0], AlphaType::Bits16, &mut out, 2).is_err());

        let mut missing_run = Writer::new();
        missing_run.put(1, 1);
        missing_run.put(0, 16);
        missing_run.put(0, 1);
        assert!(decode_alpha(&missing_run.finish(), AlphaType::Bits16, &mut out, 2).is_err());

        let mut oversized_run = Writer::new();
        oversized_run.put(1, 1);
        oversized_run.put(0, 16);
        oversized_run.put(0, 1);
        oversized_run.put(2, 4);
        assert!(decode_alpha(&oversized_run.finish(), AlphaType::Bits16, &mut out, 2).is_err());

        let mut valid = Writer::new();
        encode_alpha(&mut valid, &[u16::MAX as u32; 2], 16);
        assert!(decode_alpha(&valid.finish(), AlphaType::Bits16, &mut out, 2).is_ok());
        assert_eq!(out, [u16::MAX; 2]);
    }

    /// Rewrites `sample` (a progressive 16-bit-alpha frame of `frame`) so that the slices of its
    /// last macroblock row code `lines` lines of alpha.
    fn with_last_row_alpha_lines(sample: &[u8], frame: &Frame, lines: usize) -> Vec<u8> {
        let (hdr, start, _) = FrameHeader::parse(sample).unwrap();
        let ph = PictureHeader::parse(&sample[start..]).unwrap();
        let (width, height) = (hdr.width as usize, hdr.height as usize);
        let widths = row_slice_widths(width.div_ceil(16), ph.log2_slice_mbs);
        let last_row = height.div_ceil(16) - 1;
        let table = start + ph.header_size;
        let mut pos = table + 2 * ph.num_slices;
        let mut slices = Vec::with_capacity(ph.num_slices);
        for i in 0..ph.num_slices {
            let size = be16(sample, table + 2 * i);
            let mut slice = sample[pos..pos + size].to_vec();
            pos += size;
            if i / widths.len() == last_row {
                let k = i % widths.len();
                let x0 = 16 * widths[..k].iter().sum::<usize>();
                let alpha = frame.alpha.as_ref().unwrap();
                let vals: Vec<u32> = (0..lines)
                    .flat_map(|y| (x0..x0 + 16 * widths[k]).map(move |x| alpha[(16 * last_row + y).min(height - 1) * width + x] as u32))
                    .collect();
                let mut w = Writer::new();
                encode_alpha(&mut w, &vals, 16);
                slice.truncate((slice[0] >> 3) as usize + be16(&slice, 2) + be16(&slice, 4) + be16(&slice, 6));
                slice.extend_from_slice(&w.finish());
            }
            slices.push(slice);
        }
        let mut out = sample[..start].to_vec();
        let picture_size = 8 + slices.iter().map(|s| 2 + s.len()).sum::<usize>();
        PictureHeader { header_size: 8, picture_size, ..ph }.write(&mut out);
        for s in &slices {
            out.extend_from_slice(&(s.len() as u16).to_be_bytes());
        }
        for s in &slices {
            out.extend_from_slice(s);
        }
        let frame_size = out.len() as u32;
        out[..4].copy_from_slice(&frame_size.to_be_bytes());
        out
    }

    #[test]
    fn last_row_alpha_stops_at_the_picture_height() {
        // 24 lines: the second macroblock row has 8 lines inside the picture, and RDD 36 codes
        // alpha for those 8 only. Apple-encoded files are written that way.
        let (width, height) = (48, 24);
        let mut frame = Frame::new(width, height, ChromaFormat::Yuv444, 16, true).unwrap();
        frame.y.fill(32768);
        frame.cb.fill(32768);
        frame.cr.fill(32768);
        for (i, a) in frame.alpha.as_mut().unwrap().iter_mut().enumerate() {
            // Runs of five, and a different value on every run.
            *a = ((i / 5) as u16).wrapping_mul(4099);
        }
        let mut cfg = EncoderConfig::new(Profile::P4444, width, height);
        cfg.log2_slice_mbs = 1;
        // This crate's encoder codes only the 8 lines inside the picture per RDD 36 §5.3 / §7.5.2;
        // FFmpeg-style streams that pad the last row to 16 lines must still decode too.
        let exact = Encoder::with_config(cfg).encode(&frame).unwrap();
        let padded = with_last_row_alpha_lines(&exact, &frame, 16);
        assert!(exact.len() < padded.len());

        for sample in [&exact, &padded] {
            for threads in [false, true] {
                let decoded = decode_frame_with(sample, &DecodeOptions { bit_depth: Some(16), threads }).unwrap();
                assert_eq!(decoded.alpha, frame.alpha);
            }
        }

        // A last row that stops short of the picture height is still corrupt.
        let short = with_last_row_alpha_lines(&exact, &frame, 7);
        assert!(matches!(decode_frame(&short), Err(Error::Slice { .. })));
    }
}
