//! Writing HEIC stills (feature `encode`): 8- or 10-bit 4:2:0 HEVC, with an ICC profile or a `nclx` colour
//! description, Exif and XMP.
//!
//! The picture is cut into [`TILE`] x [`TILE`] tiles, each an HEVC intra picture of its own, joined by a `grid` item
//! (ISO/IEC 23008-12 6.6.2.3), as phones store photos: the tiles encode in parallel, and a reader can decode a part.
//! A picture no larger than a tile is a single image item.

use craft_video::hevc::{Encoder, EncoderConfig, Frame, Profile, RateControl};

/// Side of a tile, in pixels.
pub const TILE: u32 = 512;

/// The most tiles a `grid` item counts in one direction.
const MAX_TILES: u32 = 256;

/// Interleaved RGB samples, rows without padding.
#[derive(Debug, Clone, Copy)]
#[non_exhaustive]
pub enum Pixels<'a> {
    Rgb8(&'a [u8]),
    Rgb16(&'a [u16]),
}

impl Pixels<'_> {
    fn len(&self) -> usize {
        match self {
            Pixels::Rgb8(v) => v.len(),
            Pixels::Rgb16(v) => v.len(),
        }
    }

    /// The pixel that starts at sample `i`, 0..=1.
    fn rgb(&self, i: usize) -> [f32; 3] {
        match self {
            Pixels::Rgb8(v) => v.get(i..i + 3).map_or([0.0; 3], |p| [p[0], p[1], p[2]].map(|s| f32::from(s) / 255.0)),
            Pixels::Rgb16(v) => v.get(i..i + 3).map_or([0.0; 3], |p| [p[0], p[1], p[2]].map(|s| f32::from(s) / 65535.0)),
        }
    }
}

/// Bits per coded sample.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum Depth {
    #[default]
    Eight,
    Ten,
}

/// What the samples mean.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Colour<'a> {
    /// An ICC profile.
    Icc(&'a [u8]),
    /// ITU-T H.273 code points: colour primaries and transfer characteristics.
    Cicp { primaries: u8, transfer: u8 },
}

/// How [`encode`] writes a picture.
#[derive(Debug, Clone, Copy)]
#[non_exhaustive]
pub struct EncodeOptions<'a> {
    /// 1..=100, higher is better.
    pub quality: u8,
    pub depth: Depth,
    pub colour: Colour<'a>,
    /// An Exif block (a TIFF structure, without the `Exif\0\0` header).
    pub exif: Option<&'a [u8]>,
    /// An XMP packet.
    pub xmp: Option<&'a [u8]>,
}

impl<'a> EncodeOptions<'a> {
    /// 8-bit, without metadata.
    pub fn new(quality: u8, colour: Colour<'a>) -> Self {
        EncodeOptions { quality, depth: Depth::Eight, colour, exif: None, xmp: None }
    }
}

/// Why a picture was not written.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum EncodeError {
    /// The size or the samples can't be written; the text says why.
    Invalid(String),
}

impl std::fmt::Display for EncodeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let EncodeError::Invalid(why) = self;
        f.write_str(why)
    }
}

impl std::error::Error for EncodeError {}

/// The largest ICC profile written: every size in the file is 32-bit, and the boxes before the coded data, which hold
/// the profile, have 1 GiB of that.
const MAX_ICC: usize = 1 << 29;

fn invalid(why: impl Into<String>) -> EncodeError {
    EncodeError::Invalid(why.into())
}

/// The quantizer of a `quality`, on the scale JPEG encoders use, so that a number means about the same in both: from the
/// percentage libjpeg scales its tables by. Fitted to luma SSIM on eight 24 MP raws, where 90 makes files of about 3 MB, as
/// phones do.
fn qp(quality: u8) -> u8 {
    let q = f32::from(quality.clamp(1, 100));
    let percent = if q < 50.0 { 5000.0 / q } else { (200.0 - 2.0 * q).max(1.0) };
    (QP_AT_90 + QP_PER_DOUBLING * (percent / 20.0).log2()).round().clamp(QP_BEST, QP_WORST) as u8
}
/// The quantizer at quality 90, where the tables are at 20 %.
const QP_AT_90: f32 = 23.0;
/// Steps of the quantizer for tables twice as coarse.
const QP_PER_DOUBLING: f32 = 3.8;
const QP_WORST: f32 = 48.0;
const QP_BEST: f32 = 6.0;

/// BT.601 luma weights, as JPEG and phone HEICs use (matrix coefficients 6).
const MATRIX: u8 = 6;
const KR: f32 = 0.299;
const KB: f32 = 0.114;

/// Encode `width` x `height` RGB `pixels` as a HEIC file.
pub fn encode(width: u32, height: u32, pixels: Pixels<'_>, options: &EncodeOptions<'_>) -> Result<Vec<u8>, EncodeError> {
    if width == 0 || height == 0 {
        return Err(invalid("the picture is empty"));
    }
    if width.div_ceil(TILE) > MAX_TILES || height.div_ceil(TILE) > MAX_TILES {
        return Err(invalid(format!("{width} x {height}: a HEIC holds at most {} pixels a side", MAX_TILES * TILE)));
    }
    // every item has a 16-bit id: the tiles, the grid, Exif and XMP
    if u64::from(width.div_ceil(TILE)) * u64::from(height.div_ceil(TILE)) > u64::from(u16::MAX) - 3 {
        return Err(invalid(format!("{width} x {height}: more tiles than a HEIC can hold")));
    }
    let samples = (width as usize).checked_mul(height as usize).and_then(|n| n.checked_mul(3));
    if samples.is_none_or(|n| pixels.len() < n) {
        return Err(invalid(format!("{} samples are too few for {width} x {height} RGB", pixels.len())));
    }
    // (the profile is written among the boxes before the coded data, which `file` leaves 1 GiB for)
    if let Colour::Icc(icc) = options.colour
        && icc.len() > MAX_ICC
    {
        return Err(invalid("the colour profile is too large for a HEIC file"));
    }
    // 4:2:0 needs even sizes: an odd one is written a pixel larger and cropped (`clap`)
    let (even_w, even_h) = (width.next_multiple_of(2), height.next_multiple_of(2));
    let single = even_w <= TILE && even_h <= TILE;
    let (tile_w, tile_h) = if single { (even_w, even_h) } else { (TILE, TILE) };
    let (cols, rows) = (even_w.div_ceil(tile_w), even_h.div_ceil(tile_h));
    let config = config(tile_w, tile_h, options);
    let origins: Vec<(u32, u32)> = (0..rows).flat_map(|r| (0..cols).map(move |c| (c * tile_w, r * tile_h))).collect();
    let tile = |&(x, y): &(u32, u32)| encode_tile(&pixels, (width, height), (x, y), &config);
    #[cfg(not(target_arch = "wasm32"))]
    let tiles: Result<Vec<Vec<u8>>, EncodeError> = {
        use rayon::prelude::*;
        origins.par_iter().map(tile).collect()
    };
    #[cfg(target_arch = "wasm32")]
    let tiles: Result<Vec<Vec<u8>>, EncodeError> = origins.iter().map(tile).collect();
    // (the parameter sets depend on the settings alone, so every tile shares them)
    let hvcc = Encoder::new(config).map_err(|e| invalid(format!("{e:?}")))?.hvcc();
    let layout = Layout { size: (width, height), even: (even_w, even_h), tile: (tile_w, tile_h), cols, rows };
    write(&layout, tiles?, &hvcc, options)
}

fn config(width: u32, height: u32, options: &EncodeOptions<'_>) -> EncoderConfig {
    let mut c = EncoderConfig::new(width, height, 1, 1);
    c.profile = match options.depth {
        Depth::Eight => Profile::Main,
        Depth::Ten => Profile::Main10,
    };
    c.rate = RateControl::ConstantQp(qp(options.quality));
    c.keyint = 1;
    c.full_range = true;
    // 2: unspecified, the ICC profile says
    (c.colour_primaries, c.transfer_characteristics) = match options.colour {
        Colour::Icc(_) => (2, 2),
        Colour::Cicp { primaries, transfer } => (primaries, transfer),
    };
    c.matrix_coeffs = MATRIX;
    c
}

/// One tile of the picture whose top left pixel is `at`, its edges repeated past the picture's.
fn encode_tile(pixels: &Pixels<'_>, size: (u32, u32), at: (u32, u32), config: &EncoderConfig) -> Result<Vec<u8>, EncodeError> {
    let (w, h) = (config.width as usize, config.height as usize);
    let max = f32::from((1u16 << config.profile.bit_depth()) - 1);
    let mid = f32::from(1u16 << (config.profile.bit_depth() - 1));
    let quantize = |v: f32| v.round().clamp(0.0, max) as u16;
    // the picture's pixel at a place in the tile, the edges repeated past the picture's
    let rgb = |col: isize, row: usize| {
        let x = (at.0 as usize).saturating_add_signed(col).min(size.0 as usize - 1);
        let y = (at.1 as usize + row).min(size.1 as usize - 1);
        pixels.rgb((y * size.0 as usize + x) * 3)
    };
    let luma = |[r, g, b]: [f32; 3]| KR * r + (1.0 - KR - KB) * g + KB * b;
    let y: Vec<u16> =
        (0..h).flat_map(|row| (0..w).map(move |col| (col, row))).map(|(col, row)| quantize(luma(rgb(col as isize, row)) * max)).collect();
    // HEVC's default place for a chroma sample: on the even column, between the two rows. So it is the mean of both rows,
    // each weighed 1 2 1 around that column, across the tile's edge too.
    let (mut cb, mut cr) = (Vec::with_capacity(w / 2 * (h / 2)), Vec::with_capacity(w / 2 * (h / 2)));
    for (row, col) in (0..h).step_by(2).flat_map(|row| (0..w).step_by(2).map(move |col| (row, col as isize))) {
        let mut mean = [0f32; 3];
        for (dx, weight) in [(-1, 0.125), (0, 0.25), (1, 0.125)] {
            for dy in [0, 1] {
                let p = rgb(col + dx, row + dy);
                mean.iter_mut().zip(p).for_each(|(m, v)| *m += weight * v);
            }
        }
        let l = luma(mean);
        cb.push((mean[2] - l) / (2.0 * (1.0 - KB)));
        cr.push((mean[0] - l) / (2.0 * (1.0 - KR)));
    }
    let chroma = |p: Vec<f32>| -> Vec<u16> { p.into_iter().map(|v| quantize(v * max + mid)).collect() };
    let (u, v) = (chroma(cb), chroma(cr));
    let mut encoder = Encoder::new(config.clone()).map_err(|e| invalid(format!("{e:?}")))?;
    let packet = encoder.encode(&Frame { y: &y, u: &u, v: &v, y_stride: w, uv_stride: w / 2 }).map_err(|e| invalid(format!("{e:?}")))?;
    Ok(packet.data)
}

struct Layout {
    /// The picture's size.
    size: (u32, u32),
    /// Its size as written, even.
    even: (u32, u32),
    tile: (u32, u32),
    cols: u32,
    rows: u32,
}

fn boxed(kind: &[u8; 4], payload: &[u8]) -> Vec<u8> {
    let mut v = (payload.len() as u32 + 8).to_be_bytes().to_vec();
    v.extend_from_slice(kind);
    v.extend_from_slice(payload);
    v
}

fn full_box(kind: &[u8; 4], version: u8, flags: u32, payload: &[u8]) -> Vec<u8> {
    let head = u32::from(version) << 24 | flags;
    boxed(kind, &[&head.to_be_bytes(), payload].concat())
}

fn be32(values: &[u32]) -> Vec<u8> {
    values.iter().flat_map(|v| v.to_be_bytes()).collect()
}

struct Item {
    kind: &'static [u8; 4],
    data: Vec<u8>,
    /// Indices into the property list, from 1, each with whether a reader must understand it.
    props: Vec<(u8, bool)>,
    /// A tile: not a picture of its own.
    hidden: bool,
    /// The content type of a `mime` item.
    mime: Option<&'static str>,
}

/// The file: `ftyp`, `meta` and the coded data.
fn write(layout: &Layout, tiles: Vec<Vec<u8>>, hvcc: &[u8], options: &EncodeOptions<'_>) -> Result<Vec<u8>, EncodeError> {
    let bits = match options.depth {
        Depth::Eight => 8,
        Depth::Ten => 10,
    };
    let mut props: Vec<Vec<u8>> = Vec::new();
    let mut prop = |b: Vec<u8>| {
        props.push(b);
        props.len() as u8
    };
    let hvcc = prop(boxed(b"hvcC", hvcc));
    let tile_size = prop(full_box(b"ispe", 0, 0, &be32(&[layout.tile.0, layout.tile.1])));
    let pixi = prop(full_box(b"pixi", 0, 0, &[3, bits, bits, bits]));
    // the colour description always says the matrix and the range; an ICC profile says the rest
    let (primaries, transfer) = match options.colour {
        Colour::Icc(_) => (2u8, 2u8),
        Colour::Cicp { primaries, transfer } => (primaries, transfer),
    };
    let nclx = prop(boxed(b"colr", &[b"nclx".as_slice(), &[0, primaries, 0, transfer, 0, MATRIX, 0x80]].concat()));
    let mut shown = vec![(pixi, false), (nclx, false)];
    if let Colour::Icc(icc) = options.colour {
        shown.push((prop(boxed(b"colr", &[b"prof".as_slice(), icc].concat())), false));
    }
    let single = tiles.len() == 1;
    let mut tail = Vec::new();
    if layout.size != layout.even {
        // the crop's centre lies this far from the written picture's: half of what is cut, to the left and up
        let offset = |even: u32, size: u32| (size as i32 - even as i32) as u32;
        let clap = [layout.size.0, 1, layout.size.1, 1, offset(layout.even.0, layout.size.0), 2, offset(layout.even.1, layout.size.1), 2];
        tail.push((prop(boxed(b"clap", &be32(&clap))), true));
    }
    let mut items: Vec<Item> = tiles
        .into_iter()
        .map(|data| Item { kind: b"hvc1", data, props: vec![(hvcc, true), (tile_size, false)], hidden: !single, mime: None })
        .collect();
    let mut references = Vec::new();
    let tile_ids: Vec<u16> = (1..=items.len()).map(|i| i as u16).collect();
    if single {
        if let Some(only) = items.first_mut() {
            only.props.extend(shown.into_iter().chain(tail));
        }
    } else {
        let size = prop(full_box(b"ispe", 0, 0, &be32(&[layout.even.0, layout.even.1])));
        let mut grid = vec![0, 1, (layout.rows - 1) as u8, (layout.cols - 1) as u8]; // 32-bit sizes
        grid.extend(be32(&[layout.even.0, layout.even.1]));
        let props = std::iter::once((size, false)).chain(shown).chain(tail).collect();
        items.push(Item { kind: b"grid", data: grid, props, hidden: false, mime: None });
        references.push((b"dimg", items.len() as u16, tile_ids));
    }
    let primary = items.len() as u16;
    if let Some(exif) = options.exif {
        // (the offset of the TIFF header in what follows)
        items.push(Item { kind: b"Exif", data: [&[0u8; 4], exif].concat(), props: Vec::new(), hidden: true, mime: None });
        references.push((b"cdsc", items.len() as u16, vec![primary]));
    }
    if let Some(xmp) = options.xmp {
        let mime = Some("application/rdf+xml");
        items.push(Item { kind: b"mime", data: xmp.to_vec(), props: Vec::new(), hidden: true, mime });
        references.push((b"cdsc", items.len() as u16, vec![primary]));
    }
    file(&items, &props, &references, primary, options.depth)
}

fn file(items: &[Item], props: &[Vec<u8>], references: &[(&[u8; 4], u16, Vec<u16>)], primary: u16, depth: Depth) -> Result<Vec<u8>, EncodeError> {
    // `heic` promises the Main profile, `heix` allows Main 10
    let brand: &[u8] = match depth {
        Depth::Eight => b"heic",
        Depth::Ten => b"heix",
    };
    let ftyp = boxed(b"ftyp", &[brand, b"\0\0\0\0mif1", brand, b"miaf"].concat());
    let hdlr = full_box(b"hdlr", 0, 0, b"\0\0\0\0pict\0\0\0\0\0\0\0\0\0\0\0\0\0");
    let pitm = full_box(b"pitm", 0, 0, &primary.to_be_bytes());
    let count = items.len() as u16;
    let id = |i: usize| (i as u16 + 1).to_be_bytes();
    let mut entries = count.to_be_bytes().to_vec();
    for (i, item) in items.iter().enumerate() {
        let mut entry = [&id(i)[..], &[0, 0], item.kind, &[0]].concat();
        if let Some(mime) = item.mime {
            entry.extend_from_slice(mime.as_bytes());
            entry.push(0);
        }
        entries.extend(full_box(b"infe", 2, u32::from(item.hidden), &entry));
    }
    let iinf = full_box(b"iinf", 0, 0, &entries);
    let mut links = Vec::new();
    for (kind, from, to) in references {
        let mut link = [from.to_be_bytes(), (to.len() as u16).to_be_bytes()].concat();
        link.extend(to.iter().flat_map(|t| t.to_be_bytes()));
        links.extend(boxed(kind, &link));
    }
    let iref = if links.is_empty() { links } else { full_box(b"iref", 0, 0, &links) };
    let described = || items.iter().enumerate().filter(|(_, item)| !item.props.is_empty());
    let mut ipma = (described().count() as u32).to_be_bytes().to_vec();
    for (i, item) in described() {
        ipma.extend(id(i));
        ipma.push(item.props.len() as u8);
        ipma.extend(item.props.iter().map(|&(p, essential)| p | if essential { 0x80 } else { 0 }));
    }
    let iprp = boxed(b"iprp", &[boxed(b"ipco", &props.concat()), full_box(b"ipma", 0, 0, &ipma)].concat());
    let total = items.iter().try_fold(0u32, |sum, item| sum.checked_add(u32::try_from(item.data.len()).ok()?));
    // (every offset and length is 32-bit; the boxes before the data are far below what is left)
    if total.is_none_or(|total| total > u32::MAX - (1 << 30)) {
        return Err(invalid("the coded picture is too large for a HEIC file"));
    }
    let iloc = |start: u32| {
        let mut locations = vec![0x44, 0x00];
        locations.extend(count.to_be_bytes());
        let mut offset = start;
        for (i, item) in items.iter().enumerate() {
            locations.extend(id(i));
            locations.extend([0, 0, 0, 1]); // data reference 0 (this file), one extent
            locations.extend(be32(&[offset, item.data.len() as u32]));
            offset += item.data.len() as u32;
        }
        full_box(b"iloc", 0, 0, &locations)
    };
    let meta = |start: u32| full_box(b"meta", 0, 0, &[&hdlr[..], &pitm, &iloc(start), &iinf, &iref, &iprp].concat());
    let start = ftyp.len() + meta(0).len() + 8;
    let mut out = [ftyp, meta(start as u32)].concat();
    out.extend((total.unwrap_or(0) + 8).to_be_bytes());
    out.extend_from_slice(b"mdat");
    items.iter().for_each(|item| out.extend_from_slice(&item.data));
    Ok(out)
}
