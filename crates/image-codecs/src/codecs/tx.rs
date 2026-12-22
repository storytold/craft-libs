//! Writer for `.tx` textures: the tiled, MIP-mapped TIFF that OpenImageIO's `maketx` makes and
//! renderers page in tile by tile.
//!
//! The container is TIFF 6.0 (sections 14 "Differencing Predictor" and 15 "Tiled Images", tag 338
//! `ExtraSamples` in section 18) with Deflate and the floating-point predictor of Adobe's TIFF
//! Technical Note 3. What a texture stores in it follows OpenImageIO's public `maketx`
//! documentation and measurements of files that `maketx --oiio` (1.4.12) wrote from our own images:
//!
//! * classic little-endian TIFF, one directory per MIP level in the main chain, full size first,
//!   each level half the previous (rounded down) down to 1×1; no `NewSubfileType` (the levels
//!   are plain pages, as `maketx` writes them);
//! * every level tiled (64×64 by default, the 1×1 level too), samples interleaved;
//! * Deflate with predictor 2 (integer) or 3 (floating point), or no compression;
//! * alpha *associated* (premultiplied), `ExtraSamples = 1`; the caller premultiplies;
//! * `ImageDescription = "SHA-1=<hex>"`, the texture's fingerprint, and the tags 33302
//!   `PixarTextureFormat = "Plain Texture"`, 33303 `PixarWrapModes = "<s>,<t>"` and 33304
//!   `PixarFOVCOT` (width / height), repeated in every directory.
//!
//! This is not a [`Format`]: a `.tx` is a TIFF, which the TIFF decoder already reads; only this
//! writer is separate, so a texture is written only when asked for by name.

use std::borrow::Cow;
use std::io::Write;

use sha1::{Digest, Sha1};

use crate::error::CodecError;
use crate::format::Format;
use crate::image::{ChannelLayout, Image, SampleType};

/// Wrap mode of one texture axis, recorded in `PixarWrapModes` (it doesn't change the pixels).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TxWrap {
    /// Outside the texture is black (`maketx`'s default).
    #[default]
    Black,
    Clamp,
    Periodic,
    Mirror,
}

impl TxWrap {
    pub const ALL: [TxWrap; 4] = [TxWrap::Black, TxWrap::Clamp, TxWrap::Periodic, TxWrap::Mirror];

    /// The name `maketx --wrap` takes and `PixarWrapModes` stores.
    pub const fn name(self) -> &'static str {
        match self {
            TxWrap::Black => "black",
            TxWrap::Clamp => "clamp",
            TxWrap::Periodic => "periodic",
            TxWrap::Mirror => "mirror",
        }
    }

    /// The mode named `name` (as [`Self::name`] spells it).
    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|w| w.name() == name)
    }
}

/// How [`encode_tx`] writes the levels.
#[derive(Debug, Clone, PartialEq)]
pub struct TxEncodeOptions {
    /// Tile edge in pixels: a multiple of 16 (as TIFF requires), at most 1024.
    pub tile: u32,
    /// Deflate with a predictor; `false` stores the tiles uncompressed.
    pub deflate: bool,
    /// Wrap modes of the s (horizontal) and t (vertical) axis.
    pub wrap: (TxWrap, TxWrap),
    /// The `Software` tag (`None`: not written).
    pub software: Option<String>,
    /// The `DateTime` tag, `"YYYY:MM:DD HH:MM:SS"` (`None`: not written; the codec has no clock).
    /// Any other form is an error.
    pub date_time: Option<String>,
    /// Resolution in pixels per inch (`None`: not written, nor is a pair with an axis below 0.005).
    pub dpi: Option<(f64, f64)>,
    /// Hashed after the samples into the fingerprint: whatever else should make two textures
    /// differ, such as the options that shaped the lower levels.
    pub hash_extra: Option<String>,
}

impl Default for TxEncodeOptions {
    /// What renders well in general: small tiles, so a renderer pages in little more than it shows,
    /// and lossless compression.
    fn default() -> Self {
        TxEncodeOptions {
            tile: 64,
            deflate: true,
            wrap: (TxWrap::Black, TxWrap::Black),
            software: None,
            date_time: None,
            dpi: None,
            hash_extra: None,
        }
    }
}

/// The size of MIP level `n` below `(w, h)`: each level halves the previous one, rounded down and
/// never below 1, as `maketx` does (1000×600 → 500×300 → … → 3×2 → 1×1).
pub fn tx_level_sizes(w: u32, h: u32) -> Vec<(u32, u32)> {
    let mut out = vec![(w.max(1), h.max(1))];
    let (mut w, mut h) = (w.max(1), h.max(1));
    while w > 1 || h > 1 {
        w = (w / 2).max(1);
        h = (h / 2).max(1);
        out.push((w, h));
    }
    out
}

const TIFF_ASCII: u16 = 2;
const TIFF_SHORT: u16 = 3;
const TIFF_LONG: u16 = 4;
const TIFF_RATIONAL: u16 = 5;
const TIFF_FLOAT: u16 = 11;

/// One directory entry before layout: tag, type, count, value bytes (little-endian).
struct Field {
    tag: u16,
    ty: u16,
    count: u32,
    bytes: Vec<u8>,
}

impl Field {
    fn shorts(tag: u16, v: &[u16]) -> Self {
        Field { tag, ty: TIFF_SHORT, count: v.len() as u32, bytes: v.iter().flat_map(|x| x.to_le_bytes()).collect() }
    }
    fn longs(tag: u16, v: &[u32]) -> Self {
        Field { tag, ty: TIFF_LONG, count: v.len() as u32, bytes: v.iter().flat_map(|x| x.to_le_bytes()).collect() }
    }
    /// LONG values already in the file's byte order: a tile table, moved in instead of copied.
    fn long_table(tag: u16, bytes: Vec<u8>) -> Self {
        Field { tag, ty: TIFF_LONG, count: (bytes.len() / 4) as u32, bytes }
    }
    fn ascii(tag: u16, s: &str) -> Self {
        // TIFF ASCII is 7-bit and NUL-terminated; anything else is replaced, never truncated mid-char.
        let mut bytes: Vec<u8> = s.chars().map(|c| if c.is_ascii() && c != '\0' { c as u8 } else { b'?' }).collect();
        bytes.push(0);
        Field { tag, ty: TIFF_ASCII, count: bytes.len() as u32, bytes }
    }
    /// A resolution, or `None` when there is none to write: not finite, or 0 once rounded.
    fn resolution(tag: u16, v: f64) -> Option<Self> {
        // Whole hundredths are enough for a resolution and keep the fraction exact for 72 or 300.
        let num = (v.clamp(0.0, 42_949_672.0) * 100.0).round() as u32;
        if !v.is_finite() || num == 0 {
            return None;
        }
        let mut bytes = num.to_le_bytes().to_vec();
        bytes.extend_from_slice(&100u32.to_le_bytes());
        Some(Field { tag, ty: TIFF_RATIONAL, count: 1, bytes })
    }
    fn float(tag: u16, v: f32) -> Self {
        Field { tag, ty: TIFF_FLOAT, count: 1, bytes: v.to_le_bytes().to_vec() }
    }
}

fn err(e: impl std::fmt::Display) -> CodecError {
    CodecError::encode(Format::Tiff, e)
}

/// A u32 file offset, or an error when the file outgrows classic TIFF (4 GiB; `maketx` 1.4 writes
/// no BigTIFF, so neither do we).
fn offset(n: usize) -> Result<u32, CodecError> {
    u32::try_from(n).map_err(|_| err("the texture exceeds 4 GiB, the limit of a classic TIFF"))
}

/// Whether a file of `len` bytes (`None`: the sum overflowed) stays within a classic TIFF.
fn fits(len: Option<usize>) -> Result<(), CodecError> {
    offset(len.ok_or_else(|| err("the texture exceeds 4 GiB, the limit of a classic TIFF"))?).map(|_| ())
}

fn no_memory() -> CodecError {
    err("not enough memory for the texture")
}

/// Tiles encoded together (in parallel) before they are appended: bounds what is held at once.
const TILE_BATCH: usize = 16;

/// Bytes hashed between two cancellation checks (a multiple of 4, so no sample is split).
const HASH_PIECE: usize = 64 << 20;

/// Writes `levels` (full size first, as [`tx_level_sizes`] lists them) as a `.tx`.
///
/// Every level must share one layout (gray or RGB, with or without alpha) and sample type, and an
/// alpha layout must already be premultiplied. Fewer levels than the full chain are allowed (one
/// level is a texture without a MIP map), as long as each one halves the previous. The samples are
/// stored as they are; ICC, EXIF, XMP and the other metadata of the images are not written.
pub fn encode_tx(levels: &[Image], opts: &TxEncodeOptions) -> Result<Vec<u8>, CodecError> {
    encode_tx_with(levels, opts, &|| false)
}

/// [`encode_tx`] that asks `cancelled` between batches of tiles and stops with an error once it
/// says yes (the caller tells that error apart by asking again).
pub fn encode_tx_with(levels: &[Image], opts: &TxEncodeOptions, cancelled: &(dyn Fn() -> bool + Sync)) -> Result<Vec<u8>, CodecError> {
    if !crate::caps(Format::Tiff).write {
        return Err(crate::unavailable(Format::Tiff, "writing textures is not available in this build"));
    }
    let first = levels.first().ok_or_else(|| err("a texture needs at least one level"))?;
    let photometric = photometric(first.layout())?;
    check_options(opts)?;
    check_levels(first, levels)?;
    let shared = Shared {
        photometric,
        description: format!("SHA-1={}", fingerprint(levels, opts, cancelled)?),
        wraps: format!("{},{}", opts.wrap.0.name(), opts.wrap.1.name()),
        fovcot: first.width() as f32 / first.height() as f32,
    };

    let mut out: Vec<u8> = Vec::new();
    out.extend_from_slice(b"II");
    out.extend_from_slice(&42u16.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes()); // first IFD offset, patched below
    if !opts.deflate {
        // Raw samples right after the header could spell "CR\x02", the mark of a Canon raw file.
        out.extend_from_slice(&[0; 8]);
    }
    // Where the previous directory's "next IFD" pointer sits (the header's for the first level).
    let mut next_ptr = 4usize;
    for img in levels {
        let chunks = write_tiles(&mut out, &Tiles::new(img, opts), cancelled)?;
        let (ifd, next_at) = write_directory(&mut out, &shared.fields(img, opts, chunks))?;
        let link = out.get_mut(next_ptr..next_ptr + 4).ok_or_else(|| err("directory chain"))?;
        link.copy_from_slice(&offset(ifd)?.to_le_bytes());
        next_ptr = next_at;
    }
    // Growth can leave spare capacity: give it back instead of holding it while the file is saved.
    if out.capacity() - out.len() > out.len() / 8 {
        out.shrink_to_fit();
    }
    Ok(out)
}

/// `PhotometricInterpretation` of a layout a texture can have.
fn photometric(layout: ChannelLayout) -> Result<u16, CodecError> {
    match layout {
        ChannelLayout::Gray | ChannelLayout::GrayA => Ok(1),
        ChannelLayout::Rgb | ChannelLayout::Rgba => Ok(2),
        other => Err(CodecError::unsupported(Format::Tiff, format!("a .tx texture is gray or RGB, not {other:?}"))),
    }
}

fn check_options(opts: &TxEncodeOptions) -> Result<(), CodecError> {
    if opts.tile == 0 || !opts.tile.is_multiple_of(16) || opts.tile > 1024 {
        return Err(err(format!("tile size {} is not a multiple of 16 between 16 and 1024", opts.tile)));
    }
    if let Some(d) = opts.date_time.as_deref()
        && !is_tiff_date_time(d)
    {
        return Err(err(format!("date {d:?} is not \"YYYY:MM:DD HH:MM:SS\"")));
    }
    Ok(())
}

/// TIFF's fixed-width `DateTime` form (digits and separators in place; not a calendar check).
fn is_tiff_date_time(s: &str) -> bool {
    const FORM: &[u8] = b"0000:00:00 00:00:00";
    s.len() == FORM.len() && s.bytes().zip(FORM).all(|(c, &f)| if f == b'0' { c.is_ascii_digit() } else { c == f })
}

/// Each level halves the previous one and shares the first one's layout and sample type.
fn check_levels(first: &Image, levels: &[Image]) -> Result<(), CodecError> {
    let (layout, sample) = (first.layout(), first.sample_type());
    let sizes = tx_level_sizes(first.width(), first.height());
    if levels.len() > sizes.len() {
        return Err(err(format!("{} levels for a {}×{} texture, at most {}", levels.len(), first.width(), first.height(), sizes.len())));
    }
    for (i, (img, &(w, h))) in levels.iter().zip(&sizes).enumerate() {
        if img.dimensions() != (w, h) || img.layout() != layout || img.sample_type() != sample {
            let (gw, gh) = img.dimensions();
            let (gl, gs) = (img.layout(), img.sample_type());
            return Err(err(format!("level {i} is {gw}×{gh} {gl:?} {gs:?}, expected {w}×{h} {layout:?} {sample:?}")));
        }
    }
    Ok(())
}

/// SHA-1 over every level (its size, layout and type, then its samples) and the caller's extra,
/// in hex. Renderers take two textures with the same fingerprint for one, and the lower levels
/// are not derived from the stored top level alone, so its samples could match while theirs
/// don't. An identity, not a security feature.
fn fingerprint(levels: &[Image], opts: &TxEncodeOptions, cancelled: &(dyn Fn() -> bool + Sync)) -> Result<String, CodecError> {
    let mut hasher = Sha1::new();
    for img in levels {
        let sample = img.sample_type();
        hasher.update(format!("{}x{} {:?} {sample:?};", img.width(), img.height(), img.layout()));
        for piece in img.data().chunks(HASH_PIECE) {
            check_cancelled(cancelled)?;
            hasher.update(le_samples(piece, sample));
        }
    }
    hasher.update(opts.hash_extra.as_deref().unwrap_or(""));
    Ok(hasher.finalize().iter().map(|b| format!("{b:02X}")).collect())
}

fn check_cancelled(cancelled: &(dyn Fn() -> bool + Sync)) -> Result<(), CodecError> {
    if cancelled() { Err(err("cancelled")) } else { Ok(()) }
}

/// What every directory of one texture repeats.
struct Shared {
    photometric: u16,
    description: String,
    wraps: String,
    fovcot: f32,
}

impl Shared {
    /// The directory of the level `img`, whose tiles are already written, in tag order.
    fn fields(&self, img: &Image, opts: &TxEncodeOptions, chunks: Chunks) -> Vec<Field> {
        let (sample, spp) = (img.sample_type(), img.layout().channels());
        let float = matches!(sample, SampleType::F16 | SampleType::F32);
        let mut fields = vec![
            Field::longs(256, &[img.width()]),
            Field::longs(257, &[img.height()]),
            Field::shorts(258, &vec![(sample.bytes() * 8) as u16; spp]),
            Field::shorts(259, &[if opts.deflate { 8 } else { 1 }]),
            Field::shorts(262, &[self.photometric]),
            Field::ascii(270, &self.description),
            Field::shorts(274, &[1]),
            Field::shorts(277, &[spp as u16]),
            Field::shorts(284, &[1]),
            Field::shorts(322, &[opts.tile as u16]),
            Field::shorts(323, &[opts.tile as u16]),
            Field::long_table(324, chunks.offsets),
            Field::long_table(325, chunks.counts),
            Field::shorts(339, &vec![if float { 3 } else { 1 }; spp]),
            Field::ascii(33302, "Plain Texture"),
            Field::ascii(33303, &self.wraps),
            Field::float(33304, self.fovcot),
        ];
        if opts.deflate {
            fields.push(Field::shorts(317, &[if float { 3 } else { 2 }]));
        }
        if img.layout().has_alpha() {
            fields.push(Field::shorts(338, &[1]));
        }
        fields.extend(opts.software.as_deref().map(|s| Field::ascii(305, s)));
        fields.extend(opts.date_time.as_deref().map(|s| Field::ascii(306, s)));
        // Both axes or neither: one alone, or a zero, is no resolution to a reader.
        if let Some((x, y)) = opts.dpi.and_then(|(x, y)| Some((Field::resolution(282, x)?, Field::resolution(283, y)?))) {
            fields.extend([x, y, Field::shorts(296, &[2])]);
        }
        fields.sort_by_key(|f| f.tag);
        fields
    }
}

/// What the output grows by when doubling it no longer works.
const GROWTH_STEP: usize = 64 << 20;

/// Room for `n` more bytes. `try_reserve` asks for twice the capacity, which can fail (on a 32-bit
/// target it always does past 1 GiB) while the texture itself still fits, so smaller steps follow.
fn grow(out: &mut Vec<u8>, n: usize) -> Result<(), CodecError> {
    out.try_reserve(n)
        .or_else(|_| out.try_reserve_exact(n.saturating_add(GROWTH_STEP)))
        .or_else(|_| out.try_reserve_exact(n))
        .map_err(|_| no_memory())
}

/// Appends `parts` at a word boundary and gives their start. Never grows past what a classic TIFF
/// can address, and reports a lack of memory instead of aborting.
fn append(out: &mut Vec<u8>, parts: &[&[u8]]) -> Result<usize, CodecError> {
    let pad = out.len() % 2;
    let end = parts.iter().try_fold(out.len() + pad, |n, p| n.checked_add(p.len()));
    fits(end)?;
    grow(out, pad + parts.iter().map(|p| p.len()).sum::<usize>())?;
    if pad == 1 {
        out.push(0);
    }
    let at = out.len();
    for p in parts {
        out.extend_from_slice(p);
    }
    Ok(at)
}

/// Appends a directory and the values that don't fit in it; gives its position and that of its
/// next-directory pointer (0 until the next level patches it).
fn write_directory(out: &mut Vec<u8>, fields: &[Field]) -> Result<(usize, usize), CodecError> {
    let ifd = out.len() + out.len() % 2;
    let next_in_table = 2 + 12 * fields.len();
    let mut table = Vec::with_capacity(next_in_table + 4);
    // The tile tables of a large level are megabytes, so this too must not abort.
    let mut tail: Vec<u8> = Vec::new();
    let long_values = fields.iter().map(|f| f.bytes.len()).filter(|&n| n > 4);
    tail.try_reserve_exact(long_values.map(|n| n + n % 2).sum()).map_err(|_| no_memory())?;
    table.extend_from_slice(&(fields.len() as u16).to_le_bytes());
    for f in fields {
        table.extend_from_slice(&f.tag.to_le_bytes());
        table.extend_from_slice(&f.ty.to_le_bytes());
        table.extend_from_slice(&f.count.to_le_bytes());
        if f.bytes.len() <= 4 {
            let mut v = f.bytes.clone();
            v.resize(4, 0);
            table.extend_from_slice(&v);
        } else {
            // Longer values follow the directory, each at a word boundary.
            table.extend_from_slice(&offset(ifd + next_in_table + 4 + tail.len())?.to_le_bytes());
            tail.extend_from_slice(&f.bytes);
            if f.bytes.len() % 2 == 1 {
                tail.push(0);
            }
        }
    }
    table.extend_from_slice(&0u32.to_le_bytes());
    let at = append(out, &[&table, &tail])?;
    Ok((at, at + next_in_table))
}

/// Where a level's tiles are in the file, row by row, as the little-endian LONGs the directory
/// stores.
#[derive(Default)]
struct Chunks {
    offsets: Vec<u8>,
    counts: Vec<u8>,
}

/// Appends a level's tiles, a batch at a time: the compressed level is never held twice.
fn write_tiles(out: &mut Vec<u8>, tiles: &Tiles<'_>, cancelled: &(dyn Fn() -> bool + Sync)) -> Result<Chunks, CodecError> {
    let (across, down) = (tiles.w.div_ceil(tiles.edge), tiles.h.div_ceil(tiles.edge));
    let table = across.checked_mul(down).and_then(|n| n.checked_mul(4)).ok_or_else(|| err("tile count overflows"))?;
    let mut chunks = Chunks::default();
    chunks.offsets.try_reserve_exact(table).map_err(|_| no_memory())?;
    chunks.counts.try_reserve_exact(table).map_err(|_| no_memory())?;
    for ty in 0..down {
        for tx in (0..across).step_by(TILE_BATCH) {
            check_cancelled(cancelled)?;
            for tile in tiles.batch(tx..(tx + TILE_BATCH).min(across), ty)? {
                let at = append(out, &[&tile])?;
                chunks.offsets.extend_from_slice(&offset(at)?.to_le_bytes());
                chunks.counts.extend_from_slice(&offset(tile.len())?.to_le_bytes());
            }
        }
    }
    Ok(chunks)
}

/// One level cut into tiles.
struct Tiles<'a> {
    data: &'a [u8],
    w: usize,
    h: usize,
    /// Samples per pixel.
    spp: usize,
    sample: SampleType,
    /// Tile edge in pixels.
    edge: usize,
    deflate: bool,
}

impl<'a> Tiles<'a> {
    fn new(img: &'a Image, opts: &TxEncodeOptions) -> Self {
        Tiles {
            data: img.data(),
            w: img.width() as usize,
            h: img.height() as usize,
            spp: img.layout().channels(),
            sample: img.sample_type(),
            edge: opts.tile as usize,
            deflate: opts.deflate,
        }
    }

    /// Tiles `txs` of tile row `ty`, in order, encoded in parallel on native targets.
    fn batch(&self, txs: std::ops::Range<usize>, ty: usize) -> Result<Vec<Vec<u8>>, CodecError> {
        #[cfg(not(target_arch = "wasm32"))]
        {
            use rayon::prelude::*;
            txs.into_par_iter().map(|tx| self.encode(tx, ty)).collect()
        }
        #[cfg(target_arch = "wasm32")]
        {
            txs.map(|tx| self.encode(tx, ty)).collect()
        }
    }

    /// One tile as the file stores it.
    fn encode(&self, tx: usize, ty: usize) -> Result<Vec<u8>, CodecError> {
        let mut buf = self.pixels(tx, ty)?;
        if !self.deflate {
            if cfg!(target_endian = "big") {
                buf.chunks_exact_mut(self.sample.bytes()).for_each(<[u8]>::reverse);
            }
            return Ok(buf);
        }
        let row_bytes = self.edge * self.spp * self.sample.bytes();
        let mut scratch = zeroed(row_bytes)?;
        for row in buf.chunks_exact_mut(row_bytes) {
            match self.sample {
                SampleType::U8 => predict_u8(row, self.spp),
                SampleType::U16 => predict_u16(row, self.spp),
                SampleType::F16 | SampleType::F32 => predict_float(row, &mut scratch, self.spp, self.sample.bytes()),
            }
        }
        // Room for the worst case up front, so the encoder never grows the vector infallibly:
        // samples that don't compress cost 5 bytes per stored block, and a block can end after
        // 16 KiB (1/1024 is three times that), plus the zlib header and checksum.
        let mut dst = Vec::new();
        dst.try_reserve_exact(buf.len() + buf.len() / 1024 + 64).map_err(|_| no_memory())?;
        let mut enc = flate2::write::ZlibEncoder::new(dst, flate2::Compression::default());
        enc.write_all(&buf).map_err(err)?;
        enc.finish().map_err(err)
    }

    /// The tile's samples in native byte order, zero beyond the image.
    fn pixels(&self, tx: usize, ty: usize) -> Result<Vec<u8>, CodecError> {
        let px = self.spp * self.sample.bytes();
        let row_bytes = self.edge * px;
        let mut buf = zeroed(row_bytes * self.edge)?;
        let (x0, y0) = (tx * self.edge, ty * self.edge);
        let cols = self.w.saturating_sub(x0).min(self.edge);
        let rows = self.h.saturating_sub(y0).min(self.edge);
        for (r, dst) in buf.chunks_exact_mut(row_bytes).take(rows).enumerate() {
            let src = ((y0 + r) * self.w + x0) * px;
            let src = self.data.get(src..src + cols * px).ok_or_else(|| err("tile outside the image"))?;
            dst[..src.len()].copy_from_slice(src);
        }
        Ok(buf)
    }
}

/// The samples of `data` (native-endian) as little-endian bytes, as the file stores them.
fn le_samples(data: &[u8], sample: SampleType) -> Cow<'_, [u8]> {
    if cfg!(target_endian = "little") || sample.bytes() == 1 {
        return Cow::Borrowed(data);
    }
    let mut v = data.to_vec();
    for s in v.chunks_exact_mut(sample.bytes()) {
        s.reverse();
    }
    Cow::Owned(v)
}

/// A zeroed buffer of `n` bytes, or an error (not an abort) when memory runs out.
fn zeroed(n: usize) -> Result<Vec<u8>, CodecError> {
    let mut v = Vec::new();
    v.try_reserve_exact(n).map_err(|_| no_memory())?;
    v.resize(n, 0);
    Ok(v)
}

/// Horizontal differencing (predictor 2) of one row of 8-bit samples, `spp` per pixel.
fn predict_u8(row: &mut [u8], spp: usize) {
    for i in (spp..row.len()).rev() {
        row[i] = row[i].wrapping_sub(row[i - spp]);
    }
}

/// Predictor 2 for 16-bit samples: native-endian values in, differences out little-endian, in place
/// (from the end, so each sample is differenced against its still-unchanged left neighbour).
fn predict_u16(row: &mut [u8], spp: usize) {
    let s = row.as_chunks_mut::<2>().0;
    for i in (0..s.len()).rev() {
        let v = u16::from_ne_bytes(s[i]);
        let d = if i >= spp { v.wrapping_sub(u16::from_ne_bytes(s[i - spp])) } else { v };
        s[i] = d.to_le_bytes();
    }
}

/// The floating-point predictor (3, Adobe TIFF Technical Note 3): the bytes of a row are
/// regrouped by significance (all most significant bytes first, as big-endian), then
/// differenced byte by byte with a stride of one pixel.
fn predict_float(row: &mut [u8], scratch: &mut [u8], spp: usize, bps: usize) {
    let wc = row.len() / bps;
    for (i, s) in row.chunks_exact(bps).enumerate() {
        for k in 0..bps {
            // Byte k of the big-endian value: native little-endian stores it at bps-1-k.
            let b = if cfg!(target_endian = "little") { s[bps - 1 - k] } else { s[k] };
            scratch[k * wc + i] = b;
        }
    }
    row.copy_from_slice(scratch);
    for i in (spp..row.len()).rev() {
        row[i] = row[i].wrapping_sub(row[i - spp]);
    }
}
