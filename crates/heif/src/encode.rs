//! Writing HEIC stills (feature `encode`): 8- or 10-bit 4:2:0 HEVC, with an ICC profile or a `nclx` colour
//! description, Exif, XMP, a thumbnail and an HDR gain map.
//!
//! The picture is cut into [`TILE`] x [`TILE`] tiles, each an HEVC intra picture of its own, joined by a `grid` item
//! (ISO/IEC 23008-12 6.6.2.3), as phones store photos: the tiles encode in parallel, and a reader can decode a part.
//! A picture no larger than a tile is a single image item.

pub use craft_gainmap::{GainImage, GainMapMeta};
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

/// An HDR gain map (ISO 21496-1) of the picture, as [`craft_gainmap::compute`] measures it: a reader that knows gain
/// maps shows the HDR rendition, any other the picture as it is.
///
/// It is written as a tone map item (`tmap`, ISO/IEC 23008-12) made from the picture and the gain map.
#[derive(Debug, Clone, Copy)]
#[non_exhaustive]
pub struct GainMap<'a> {
    /// The map's 8-bit codes, one channel or three, of any size.
    pub image: &'a GainImage,
    /// How to read the codes. The gain applies in the picture's own primaries.
    pub meta: &'a GainMapMeta,
}

impl<'a> GainMap<'a> {
    pub fn new(image: &'a GainImage, meta: &'a GainMapMeta) -> Self {
        GainMap { image, meta }
    }
}

/// How [`encode`] writes a picture.
#[derive(Debug, Clone, Copy)]
#[non_exhaustive]
pub struct EncodeOptions<'a> {
    /// 1..=100, higher is better.
    pub quality: u8,
    pub depth: Depth,
    pub colour: Colour<'a>,
    /// An Exif block (a TIFF structure, without the `Exif\0\0` header). An empty one is not written.
    pub exif: Option<&'a [u8]>,
    /// An XMP packet. An empty one is not written.
    pub xmp: Option<&'a [u8]>,
    /// The long edge of a thumbnail item to write, at most [`TILE`]: a picture no larger than that gets none, and so
    /// does 0. Phones write one of about 320.
    pub thumbnail: u32,
    /// An HDR gain map.
    pub gain_map: Option<GainMap<'a>>,
}

impl<'a> EncodeOptions<'a> {
    /// 8-bit, without metadata, a thumbnail or a gain map.
    pub fn new(quality: u8, colour: Colour<'a>) -> Self {
        EncodeOptions { quality, depth: Depth::Eight, colour, exif: None, xmp: None, thumbnail: 0, gain_map: None }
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

/// The tiles of a picture, if a `grid` can hold them.
fn tile_count((width, height): (u32, u32)) -> Result<u64, EncodeError> {
    if width.div_ceil(TILE) > MAX_TILES || height.div_ceil(TILE) > MAX_TILES {
        return Err(invalid(format!("{width} x {height}: a HEIC holds at most {} pixels a side", MAX_TILES * TILE)));
    }
    Ok(u64::from(width.div_ceil(TILE)) * u64::from(height.div_ceil(TILE)))
}

/// Encode `width` x `height` RGB `pixels` as a HEIC file.
pub fn encode(width: u32, height: u32, pixels: Pixels<'_>, options: &EncodeOptions<'_>) -> Result<Vec<u8>, EncodeError> {
    if width == 0 || height == 0 {
        return Err(invalid("the picture is empty"));
    }
    let mut tiles = tile_count((width, height))?;
    if let Some(GainMap { image, meta }) = options.gain_map {
        let size = (u32::try_from(image.width).unwrap_or(u32::MAX), u32::try_from(image.height).unwrap_or(u32::MAX));
        if size.0 == 0 || size.1 == 0 || !matches!(image.channels, 1 | 3) {
            return Err(invalid("the gain map must have pixels, of one channel or three"));
        }
        tiles += tile_count(size)?;
        let samples = image.width.checked_mul(image.height).and_then(|n| n.checked_mul(image.channels));
        if samples.is_none_or(|n| image.data.len() < n) {
            return Err(invalid("the gain map's samples are too few for its size"));
        }
        if !meta.is_valid() || meta.multichannel != (image.channels == 3) {
            return Err(invalid("the gain map's metadata does not fit it"));
        }
        // (a gamma that rounds to 0 or headrooms that round to the same can't be read back, and a negative headroom or a
        // value past the file's range would be read back as another)
        if !GainMapMeta::from_iso(&iso_metadata(meta)).is_some_and(|read| reads_as(&read, meta)) {
            return Err(invalid("the gain map's metadata is out of the range a file can hold"));
        }
    }
    // every item has a 16-bit id: the tiles, their grids, the thumbnail, the tone map, Exif and XMP
    if tiles > u64::from(u16::MAX) - 6 {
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
    let source = |i: usize| pixels.rgb(i * 3);
    let picture = code(&source, (width, height), &config(options.depth, options.colour, options.quality))?;
    let thumbnail = thumbnail_size((width, height), options.thumbnail)
        .map(|size| {
            let small = shrink(&pixels, (width, height), size);
            let source = |i: usize| small.get(i).copied().unwrap_or_default();
            code(&source, size, &config(Depth::Eight, options.colour, options.quality))
        })
        .transpose()?;
    let gain_map = options
        .gain_map
        .map(|GainMap { image, meta }| {
            let source = |i: usize| {
                let code = |c: usize| image.data.get(i * image.channels + c).map_or(0.0, |&v| f32::from(v) / 255.0);
                if image.channels == 3 { [code(0), code(1), code(2)] } else { [code(0); 3] }
            };
            // the codes are not colours: no primaries or transfer describes them
            let config = config(Depth::Eight, Colour::Cicp { primaries: UNSPECIFIED, transfer: UNSPECIFIED }, options.quality);
            Ok((code(&source, (image.width as u32, image.height as u32), &config)?, meta))
        })
        .transpose()?;
    write(picture, thumbnail, gain_map, options)
}

/// ISO 21496-1's metadata as JPEG carries it after the namespace.
fn iso_metadata(meta: &GainMapMeta) -> Vec<u8> {
    meta.to_iso().get(craft_gainmap::ISO_URN.len()..).unwrap_or_default().to_vec()
}

/// Whether `read`, parsed from what the file holds, is `meta` to the file's millionths.
fn reads_as(read: &GainMapMeta, meta: &GainMapMeta) -> bool {
    let near = |a: f32, b: f32| (a - b).abs() <= 1e-6 + b.abs() * f32::EPSILON;
    let channels = if meta.multichannel { 3 } else { 1 };
    let all = |a: &[f32; 3], b: &[f32; 3]| a.iter().zip(b).take(channels).all(|(a, b)| near(*a, *b));
    near(read.base_headroom, meta.base_headroom)
        && near(read.alternate_headroom, meta.alternate_headroom)
        && all(&read.min, &meta.min)
        && all(&read.max, &meta.max)
        && all(&read.gamma, &meta.gamma)
        && all(&read.base_offset, &meta.base_offset)
        && all(&read.alternate_offset, &meta.alternate_offset)
}

/// The thumbnail's size: `edge` on the long side, the shape kept. None when the picture is that small already.
fn thumbnail_size((width, height): (u32, u32), edge: u32) -> Option<(u32, u32)> {
    let (edge, long) = (edge.min(TILE), width.max(height));
    let side = |v: u32| ((u64::from(v) * u64::from(edge) + u64::from(long) / 2) / u64::from(long)).max(1) as u32;
    (edge > 0 && long > edge).then(|| (side(width), side(height)))
}

/// The picture scaled down to `to`, each pixel the mean of those it covers.
pub(crate) fn shrink(pixels: &Pixels<'_>, (width, height): (u32, u32), to: (u32, u32)) -> Vec<[f32; 3]> {
    let span = |i: u32, from: u32, to: u32| {
        let at = |i: u32| (u64::from(i) * u64::from(from) / u64::from(to)) as usize;
        at(i)..at(i + 1).max(at(i) + 1)
    };
    let row = |y: u32| {
        (0..to.0).map(move |x| {
            let (xs, ys) = (span(x, width, to.0), span(y, height, to.1));
            let count = (xs.len() * ys.len()) as f64;
            // (in f64: an f32 sum of ones stops growing at 2^24)
            let sum = ys.flat_map(|sy| xs.clone().map(move |sx| (sy * width as usize + sx) * 3)).fold([0f64; 3], |mut sum, i| {
                sum.iter_mut().zip(pixels.rgb(i)).for_each(|(s, v)| *s += f64::from(v));
                sum
            });
            sum.map(|s| (s / count) as f32)
        })
    };
    (0..to.1).flat_map(row).collect()
}

/// A picture coded as tiles.
struct Coded {
    layout: Layout,
    tiles: Vec<Vec<u8>>,
    /// The tiles' shared `hvcC`.
    hvcc: Vec<u8>,
    bits: u8,
}

/// The pixel `i` of a picture, rows without padding, 0..=1.
type Source<'a> = dyn Fn(usize) -> [f32; 3] + Sync + 'a;

/// Code a picture of `size`; `config` says all but the size of the coded pictures.
fn code(source: &Source<'_>, size: (u32, u32), config: &EncoderConfig) -> Result<Coded, EncodeError> {
    // 4:2:0 needs even sizes: an odd one is written a pixel larger and cropped (`clap`)
    let even = (size.0.next_multiple_of(2), size.1.next_multiple_of(2));
    let single = even.0 <= TILE && even.1 <= TILE;
    let (tile_w, tile_h) = if single { even } else { (TILE, TILE) };
    let (cols, rows) = (even.0.div_ceil(tile_w), even.1.div_ceil(tile_h));
    let mut config = config.clone();
    (config.width, config.height) = (tile_w, tile_h);
    let origins: Vec<(u32, u32)> = (0..rows).flat_map(|r| (0..cols).map(move |c| (c * tile_w, r * tile_h))).collect();
    let tile = |&(x, y): &(u32, u32)| encode_tile(source, size, (x, y), &config);
    #[cfg(not(target_arch = "wasm32"))]
    let tiles: Result<Vec<Vec<u8>>, EncodeError> = {
        use rayon::prelude::*;
        origins.par_iter().map(tile).collect()
    };
    #[cfg(target_arch = "wasm32")]
    let tiles: Result<Vec<Vec<u8>>, EncodeError> = origins.iter().map(tile).collect();
    let bits = config.profile.bit_depth();
    // (the parameter sets depend on the settings alone, so every tile shares them)
    let hvcc = Encoder::new(config).map_err(|e| invalid(format!("{e:?}")))?.hvcc();
    let layout = Layout { size, even, tile: (tile_w, tile_h), cols, rows };
    Ok(Coded { layout, tiles: tiles?, hvcc, bits })
}

/// The settings of the coded pictures, their size left to [`code`].
fn config(depth: Depth, colour: Colour<'_>, quality: u8) -> EncoderConfig {
    let mut c = EncoderConfig::new(TILE, TILE, 1, 1);
    c.profile = match depth {
        Depth::Eight => Profile::Main,
        Depth::Ten => Profile::Main10,
    };
    c.rate = RateControl::ConstantQp(qp(quality));
    c.keyint = 1;
    c.full_range = true;
    (c.colour_primaries, c.transfer_characteristics) = code_points(colour);
    c.matrix_coeffs = MATRIX;
    c
}

/// The H.273 code point of primaries or a transfer that are not said.
const UNSPECIFIED: u8 = 2;
/// The H.273 transfer of SMPTE ST 2084 (PQ), an HDR one.
const PQ: u8 = 16;

/// The primaries and transfer of a `nclx`; an ICC profile says them instead.
fn code_points(colour: Colour<'_>) -> (u8, u8) {
    match colour {
        Colour::Icc(_) => (UNSPECIFIED, UNSPECIFIED),
        Colour::Cicp { primaries, transfer } => (primaries, transfer),
    }
}

/// One tile of the picture whose top left pixel is `at`, its edges repeated past the picture's.
fn encode_tile(source: &Source<'_>, size: (u32, u32), at: (u32, u32), config: &EncoderConfig) -> Result<Vec<u8>, EncodeError> {
    let (w, h) = (config.width as usize, config.height as usize);
    let max = f32::from((1u16 << config.profile.bit_depth()) - 1);
    let mid = f32::from(1u16 << (config.profile.bit_depth() - 1));
    let quantize = |v: f32| v.round().clamp(0.0, max) as u16;
    // the picture's pixel at a place in the tile, the edges repeated past the picture's
    let rgb = |col: isize, row: usize| {
        let x = (at.0 as usize).saturating_add_signed(col).min(size.0 as usize - 1);
        let y = (at.1 as usize + row).min(size.1 as usize - 1);
        source(y * size.0 as usize + x)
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

/// The items, their properties and the references between them.
#[derive(Default)]
struct Meta {
    items: Vec<Item>,
    props: Vec<Vec<u8>>,
    references: Vec<(&'static [u8; 4], u16, Vec<u16>)>,
}

impl Meta {
    /// Adds a property, returning its index.
    fn prop(&mut self, boxed: Vec<u8>) -> u8 {
        self.props.push(boxed);
        self.props.len() as u8
    }

    /// Adds an item, returning its id.
    fn item(&mut self, kind: &'static [u8; 4], data: Vec<u8>, props: Vec<(u8, bool)>, hidden: bool) -> u16 {
        self.items.push(Item { kind, data, props, hidden, mime: None });
        self.items.len() as u16
    }

    fn ispe(&mut self, (width, height): (u32, u32)) -> u8 {
        self.prop(full_box(b"ispe", 0, 0, &be32(&[width, height])))
    }

    fn pixi(&mut self, bits: u8) -> u8 {
        self.prop(full_box(b"pixi", 0, 0, &[3, bits, bits, bits]))
    }

    /// The colour description: the `nclx` always says the matrix and the range; an ICC profile says the rest.
    fn colour(&mut self, colour: Colour<'_>) -> Vec<(u8, bool)> {
        let (primaries, transfer) = code_points(colour);
        let nclx = self.prop(boxed(b"colr", &[b"nclx".as_slice(), &[0, primaries, 0, transfer, 0, MATRIX, 0x80]].concat()));
        let mut all = vec![(nclx, false)];
        if let Colour::Icc(icc) = colour {
            all.push((self.prop(boxed(b"colr", &[b"prof".as_slice(), icc].concat())), false));
        }
        all
    }

    /// Adds a coded picture as one image item, or as tiles joined by a `grid`, and returns the id of the item that is
    /// the whole picture. `colour` are the properties of its colour description.
    fn picture(&mut self, picture: Coded, colour: &[(u8, bool)], hidden: bool) -> u16 {
        let Coded { layout, tiles, hvcc, bits } = picture;
        let hvcc = self.prop(boxed(b"hvcC", &hvcc));
        let tile_size = self.ispe(layout.tile);
        let mut shown = vec![(self.pixi(bits), false)];
        shown.extend_from_slice(colour);
        if layout.size != layout.even {
            // the crop's centre lies this far from the written picture's: half of what is cut, to the left and up
            let offset = |even: u32, size: u32| (size as i32 - even as i32) as u32;
            let clap = [layout.size.0, 1, layout.size.1, 1, offset(layout.even.0, layout.size.0), 2, offset(layout.even.1, layout.size.1), 2];
            shown.push((self.prop(boxed(b"clap", &be32(&clap))), true));
        }
        let single = tiles.len() == 1;
        let mut coded = vec![(hvcc, true), (tile_size, false)];
        if !single {
            // the tiles say their colours too: ImageIO reads them there for the HDR rendition of an 8-bit picture
            coded.extend_from_slice(colour);
        }
        let tile_ids: Vec<u16> = tiles.into_iter().map(|data| self.item(b"hvc1", data, coded.clone(), hidden || !single)).collect();
        if let ([only], Some(item)) = (&tile_ids[..], self.items.last_mut()) {
            item.props.extend(shown);
            return *only;
        }
        let props = std::iter::once((self.ispe(layout.even), false)).chain(shown).collect();
        let mut grid = vec![0, 1, (layout.rows - 1) as u8, (layout.cols - 1) as u8]; // 32-bit sizes
        grid.extend(be32(&[layout.even.0, layout.even.1]));
        let id = self.item(b"grid", grid, props, hidden);
        self.references.push((b"dimg", id, tile_ids));
        id
    }
}

/// The file: `ftyp`, `meta` and the coded data.
fn write(
    picture: Coded,
    thumbnail: Option<Coded>,
    gain_map: Option<(Coded, &GainMapMeta)>,
    options: &EncodeOptions<'_>,
) -> Result<Vec<u8>, EncodeError> {
    let size = picture.layout.size;
    let mut meta = Meta::default();
    let colour = meta.colour(options.colour);
    let primary = meta.picture(picture, &colour, false);
    if let Some(thumbnail) = thumbnail {
        let id = meta.picture(thumbnail, &colour, false);
        meta.references.push((b"thmb", id, vec![primary]));
    }
    // the images Exif and XMP describe
    let mut described = vec![primary];
    let mut alternatives = None;
    if let Some((gain_map, gain_meta)) = gain_map {
        let gain_colour = meta.colour(Colour::Cicp { primaries: UNSPECIFIED, transfer: UNSPECIFIED });
        let gain = meta.picture(gain_map, &gain_colour, true);
        // The tone map's properties describe the HDR rendition: the picture's size and primaries, more than 8 bits, and
        // an HDR transfer. An ICC profile names the primaries, so it is the rendition's too (the same box: the file
        // holds the profile once).
        let mut props = vec![(meta.ispe(size), false), (meta.pixi(10), false)];
        props.extend(match options.colour {
            Colour::Icc(_) => colour.clone(),
            Colour::Cicp { primaries, .. } => meta.colour(Colour::Cicp { primaries, transfer: PQ }),
        });
        // a ToneMapImage: its version, then the metadata
        let data = [&[0u8][..], &iso_metadata(gain_meta)].concat();
        let tone_map = meta.item(b"tmap", data, props, false);
        meta.references.push((b"dimg", tone_map, vec![primary, gain]));
        described.push(tone_map);
        alternatives = Some([tone_map, primary]);
    }
    if let Some(exif) = options.exif.filter(|exif| !exif.is_empty()) {
        // (the offset of the TIFF header in what follows)
        let id = meta.item(b"Exif", [&[0u8; 4], exif].concat(), Vec::new(), true);
        meta.references.push((b"cdsc", id, described.clone()));
    }
    if let Some(xmp) = options.xmp.filter(|xmp| !xmp.is_empty()) {
        let id = meta.item(b"mime", xmp.to_vec(), Vec::new(), true);
        if let Some(item) = meta.items.last_mut() {
            item.mime = Some("application/rdf+xml");
        }
        meta.references.push((b"cdsc", id, described.clone()));
    }
    file(&meta, primary, alternatives, options.depth)
}

fn file(meta: &Meta, primary: u16, alternatives: Option<[u16; 2]>, depth: Depth) -> Result<Vec<u8>, EncodeError> {
    let Meta { items, props, references } = meta;
    // `heic` promises the Main profile, `heix` allows Main 10
    let brand: &[u8] = match depth {
        Depth::Eight => b"heic",
        Depth::Ten => b"heix",
    };
    let tone_map: &[u8] = if alternatives.is_some() { b"tmap" } else { b"" };
    let ftyp = boxed(b"ftyp", &[brand, b"\0\0\0\0mif1", brand, b"miaf", tone_map].concat());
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
    // `altr`: show the first of these that you can
    let grpl = alternatives.map_or_else(Vec::new, |[first, second]| {
        let group = be32(&[u32::from(count) + 1, 2, u32::from(first), u32::from(second)]);
        boxed(b"grpl", &full_box(b"altr", 0, 0, &group))
    });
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
    let meta_box = |start: u32| full_box(b"meta", 0, 0, &[&hdlr[..], &pitm, &iloc(start), &iinf, &iref, &iprp, &grpl].concat());
    let start = ftyp.len() + meta_box(0).len() + 8;
    let mut out = [ftyp, meta_box(start as u32)].concat();
    out.extend((total.unwrap_or(0) + 8).to_be_bytes());
    out.extend_from_slice(b"mdat");
    items.iter().for_each(|item| out.extend_from_slice(&item.data));
    Ok(out)
}
