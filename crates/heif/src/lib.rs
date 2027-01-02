//! `craft-heif`: the optional HEIF / HEIC (iPhone and Mac photo) decoder.
//!
//! `heic-rs`, a pure-Rust HEIF container and HEVC still-picture decoder, reads the container and
//! reconstructs the coded pictures (bit-exact against libde265 on iPhone photos); this crate turns
//! them into RGB itself (`ycc`) so the colours match libheif: it honours the HEVC VUI's range
//! and matrix (`vui`) where heic-rs assumes BT.709 limited range, and upsamples chroma like
//! libheif. Single pictures and grid-tiled photos, 8- to 16-bit, monochrome, alpha auxiliary
//! images, ICC, EXIF and XMP. The API is plain data ([`Info`], [`Decoded`], [`Error`]) so the
//! crate knows nothing about any app; each app's codec layer adapts it behind its own optional
//! `heif` feature. Moved from LightCraft's `lightcraft-heif`; it also replaces PhotoCraft's
//! `photocraft-heif`.
//!
//! HEIF records orientation in the container (`irot`/`imir`, plus a `clap` crop), not in EXIF.
//! [`Options::apply_transforms`] applies them; with it off, the pixels come back as coded.
//! Auxiliary images other than alpha (HDR gain maps, depth maps) are ignored.
//!
//! Never panics: heic-rs is young, so every call into it runs under `catch_unwind` and a panic
//! inside it becomes [`Error::Malformed`].

#![forbid(unsafe_code)]
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]

#[cfg(feature = "decode")]
mod census;
#[cfg(feature = "metadata")]
pub mod items;
#[cfg(feature = "decode")]
mod orient;
/// Lossless synthetic HEIF files for tests, here and in the crates above (feature `test-support`,
/// or its former name `testdata`).
#[cfg(any(test, feature = "test-support"))]
#[doc(hidden)]
pub mod testdata;
#[cfg(feature = "decode")]
mod vui;
#[cfg(feature = "decode")]
mod ycc;

#[cfg(feature = "decode")]
use heic_rs::context::Context;
#[cfg(feature = "decode")]
use heic_rs::hevc::Frame;
#[cfg(feature = "decode")]
use heic_rs::props::ItemProps;
#[cfg(feature = "decode")]
use heic_rs::props::colr::Range;

/// What a HEIF file declares, read from the container alone (no pixel is decoded).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Info {
    /// Size after the container transforms (rotation, mirror, crop): what a viewer shows.
    pub width: u32,
    pub height: u32,
    /// Size as coded, before the transforms.
    pub coded_width: u32,
    pub coded_height: u32,
    /// The image has an alpha auxiliary image used by the decoder.
    pub has_alpha: bool,
    /// Bits per sample as coded (8 for most photos, 10 for HDR-capable ones).
    pub bit_depth: u8,
}

/// Decode settings.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Options {
    /// Refuse images with more pixels than this (checked before decoding).
    pub max_pixels: u64,
    /// Apply the container's rotation, mirror and crop (`irot`/`imir`/`clap`). A `clap` that is below
    /// one pixel on a side or reaches outside the image crops nothing.
    pub apply_transforms: bool,
    /// Whose chroma upsampling to match.
    pub chroma: Chroma,
}

impl Default for Options {
    fn default() -> Self {
        Options { max_pixels: 1 << 28, apply_transforms: true, chroma: Chroma::Libheif }
    }
}

/// How 4:2:0 and 4:2:2 chroma is brought to full resolution. The two differ only next to sharp
/// colour edges, where Apple's blends the neighbouring column and, for 4:2:0, the neighbouring row.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Chroma {
    /// libheif: each chroma sample covers its luma block, blended only after an odd `clap` crop.
    Libheif,
    /// Apple's decoder (and so Photoshop on macOS): a left-sited bilinear filter.
    Apple,
}

/// How the file describes its colour: the code points of ITU-T H.273, from the `colr` `nclx`
/// box, else the HEVC VUI, else the standard defaults (2 = unspecified, limited range).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Colour {
    pub primaries: u16,
    pub transfer: u16,
    pub matrix: u16,
    pub full_range: bool,
}

/// A decoded image: interleaved RGB or RGBA, 16 bits per sample whatever the coded depth,
/// row-major, no padding.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Decoded {
    pub width: u32,
    pub height: u32,
    /// Four channels (RGBA) instead of three (RGB).
    pub has_alpha: bool,
    /// Bits per sample as coded.
    pub bit_depth: u8,
    pub data: Vec<u16>,
    pub colour: Colour,
    /// The primary image's ICC profile.
    pub icc: Option<Vec<u8>>,
    /// EXIF as a TIFF structure (without HEIF's offset header). Its Orientation tag only mirrors
    /// what the container says; it is returned verbatim.
    pub exif: Option<Vec<u8>>,
    /// The first XMP packet of the primary image that is valid UTF-8.
    pub xmp: Option<String>,
}

/// What [`decode_ne_bytes`] returns: a [`Decoded`] whose samples are bytes.
#[cfg(feature = "decode")]
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct DecodedNeBytes {
    /// Pixels in a row of `data`, after any transform.
    pub width: u32,
    /// Rows in `data`, after any transform.
    pub height: u32,
    /// Four channels (RGBA) instead of three (RGB).
    pub has_alpha: bool,
    /// Bits per sample as coded.
    pub bit_depth: u8,
    /// The samples of [`Decoded::data`], each as two bytes in native order.
    pub data: Vec<u8>,
    /// As [`Decoded::colour`].
    pub colour: Colour,
    /// As [`Decoded::icc`].
    pub icc: Option<Vec<u8>>,
    /// As [`Decoded::exif`].
    pub exif: Option<Vec<u8>>,
    /// As [`Decoded::xmp`].
    pub xmp: Option<String>,
}

/// How the pixel code stores a 16-bit sample.
#[cfg(feature = "decode")]
pub(crate) trait Sample: Copy + Default + Send {
    fn from_u16(v: u16) -> Self;
}

#[cfg(feature = "decode")]
impl Sample for u16 {
    fn from_u16(v: u16) -> Self {
        v
    }
}

#[cfg(feature = "decode")]
impl Sample for [u8; 2] {
    fn from_u16(v: u16) -> Self {
        v.to_ne_bytes()
    }
}

/// `len` zero samples, or an error when there is no memory for them.
#[cfg(feature = "decode")]
pub(crate) fn zeroed<T: Sample>(len: usize) -> Result<Vec<T>, Error> {
    let mut out = Vec::new();
    out.try_reserve_exact(len).map_err(|_| Error::Limit(format!("no memory for {len} samples")))?;
    out.resize(len, T::default());
    Ok(out)
}

/// Why a file could not be decoded.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    /// A valid file using something this decoder does not handle (image sequences, overlays…).
    Unsupported(&'static str),
    /// The image is larger than [`Options::max_pixels`] or holds an oversized box.
    Limit(String),
    /// Broken or truncated data (or a decoder bug, reported the same way).
    Malformed(String),
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Error::Unsupported(m) => write!(f, "unsupported HEIF: {m}"),
            Error::Limit(m) => write!(f, "limit exceeded: {m}"),
            Error::Malformed(m) => write!(f, "malformed HEIF: {m}"),
        }
    }
}

impl std::error::Error for Error {}

/// The primary image's EXIF and XMP packet, read from the box structure alone ([`items::read`]):
/// what a build without the decoder (`--no-default-features --features metadata`) has.
#[cfg(all(feature = "metadata", not(feature = "decode")))]
pub fn read_metadata(bytes: &[u8]) -> Result<(Option<Vec<u8>>, Option<String>), Error> {
    items::read(bytes)
}

#[cfg(any(feature = "decode", feature = "metadata"))]
const SEQUENCE: &str = "this file holds an image sequence; only HEIF still images can be opened";

#[cfg(feature = "decode")]
/// heic-rs 0.1.1 reconstructs 4:2:0 and monochrome pictures exactly but fails on the 4:2:2 and
/// 4:4:4 ones some cameras write (Canon and Sony "HIF"); those failures are reported as this.
const CHROMA_422_444: &str = "4:2:2 and 4:4:4 HEIF images (as some Canon and Sony cameras write) can't be decoded yet";

#[cfg(feature = "decode")]
pub(crate) fn err(e: heic_rs::Error) -> Error {
    match e {
        heic_rs::Error::Unsupported(what) => Error::Unsupported(what),
        // The primary item is neither an HEVC picture nor a grid of them.
        heic_rs::Error::MissingBox("hvcC") => Error::Unsupported("the image is an overlay, an identity derivation or not HEVC-coded"),
        heic_rs::Error::PixelLimit { .. } | heic_rs::Error::BoxTooLarge { .. } => Error::Limit(e.to_string()),
        e => Error::Malformed(e.to_string()),
    }
}

#[cfg(feature = "decode")]
/// Runs `f`, turning a heic-rs panic into an error. PhotoCraft's fuzzing found two
/// out-of-range slices in heic-rs 0.1.1 on malformed files: in its box parser (`boxes.rs:130`)
/// and during reconstruction (`hevc/decode/recon.rs:70`).
fn guarded<T>(f: impl FnOnce() -> Result<T, Error>) -> Result<T, Error> {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(f)).unwrap_or_else(|_| Err(Error::Malformed("the HEIF decoder failed on this file".into())))
}

#[cfg(feature = "decode")]
/// Reads the container's declared size, depth and alpha without decoding pixels, so callers can
/// check their limits first. Also refuses a file cut short: every coded picture of the primary
/// image must lie within `bytes`.
pub fn probe(bytes: &[u8]) -> Result<Info, Error> {
    guarded(|| probe_unguarded(bytes))
}

#[cfg(feature = "decode")]
fn probe_unguarded(bytes: &[u8]) -> Result<Info, Error> {
    census::cap(bytes)?;
    // No `meta` box: no still image, only a `moov` image sequence (a video track).
    let open_error = |e| match e {
        heic_rs::Error::MissingBox("meta") => Error::Unsupported(SEQUENCE),
        e => err(e),
    };
    let ctx = Context::open(bytes).map_err(open_error)?;
    check_lookups(&ctx)?;
    // Counts the properties of every item that decoding reads, each time before heic-rs reads them.
    let mut reads = PropertyReads::within(&ctx);
    let id = ctx.meta.primary;
    // heic-rs 0.1.4 caps the size of what it assembles, not the work: an item built from other
    // items (`iloc` construction method 2) is rebuilt once per extent, so a chain of such items
    // multiplies at every level while each result stays small. Count those visits from the
    // `iloc` table before reconstructing anything: the primary item first (`Context::grid` and
    // `Context::coded_size` rebuild its descriptor), then its alpha plane and, when that is a grid,
    // its tiles, then every tile reference, repeats included.
    let mut visits = 0_usize;
    item_visits(&ctx, id, 0, &mut visits)?;
    reads.item(id)?;
    let props = ctx.props(id).map_err(err)?;
    // `Context::coded_size` reads an item without `ispe` from its parameter sets
    check_item_parameter_sets(&props)?;
    let tiles = ctx.grid(id).map_err(err)?.map(|(_, tiles)| tiles);
    if let Some(tiles) = &tiles {
        reads.items(tiles)?;
    }
    reads.alpha_search(id)?;
    let (coded_width, coded_height) = ctx.coded_size(id, &props).map_err(err)?;
    // `heic_rs::probe` refuses a file whose `clap` is larger than the image, so the size after the
    // transforms is calculated here.
    let (width, height) = orient::displayed_size(coded_width, coded_height, &props.transforms);
    let bit_depth = coded_depth(&ctx, &props, tiles.as_deref())?;
    let mut coded = tiles.unwrap_or_else(|| vec![id]);
    let alpha = ctx.alpha_item(id).map_err(err)?;
    if let Some(alpha) = alpha {
        item_visits(&ctx, alpha, 0, &mut visits)?;
        // an alpha plane may be a grid too: its tiles are rebuilt when it is decoded
        if let Some((_, tiles)) = ctx.grid(alpha).map_err(err)? {
            for &tile in tiles.iter().filter(|&&tile| tile != alpha) {
                item_visits(&ctx, tile, 0, &mut visits)?;
            }
            reads.items(&tiles)?;
        }
    }
    for &item in coded.iter().filter(|&&item| item != id) {
        item_visits(&ctx, item, 0, &mut visits)?;
    }
    // A `dimg` listing may name the same tile more than once, or tiles that are stored once, and
    // reconstructable items are moreover rebuilt for every extent that references them in heic-rs
    // 0.1.4. For the size check each stored picture counts once, as it is decoded: the total reconstruction (all of it assembled from
    // `bytes` by heic-rs) is held below one copy of the file, above which a repeat or chain
    // wants more bytes than exist. Order doesn't matter here: this only checks that every
    // tile's bytes lie in the file.
    coded = first_with_coding(&ctx, &coded)?;
    coded.sort_unstable();
    coded.dedup();
    let mut reconstructed = 0_usize;
    for item in coded {
        reconstructed = reconstructed.saturating_add(ctx.item_data(item).map_err(err)?.len());
        if reconstructed > bytes.len() {
            return Err(Error::Limit(format!(
                "the container holds {reconstructed} bytes of item data, over the {} bytes of the file itself",
                bytes.len()
            )));
        }
    }
    Ok(Info { width, height, coded_width, coded_height, has_alpha: alpha.is_some(), bit_depth })
}

#[cfg(feature = "decode")]
/// The luma bit depth of an image with the properties `props`, a grid of `tiles` or a coded
/// picture. A grid without a depth of its own takes its first tile's. An image without a codec
/// configuration, or a grid whose first tile has no size, is an error.
fn coded_depth(ctx: &Context<'_>, props: &ItemProps<'_>, tiles: Option<&[u32]>) -> Result<u8, Error> {
    let first = tiles.and_then(<[u32]>::first).map(|&tile| ctx.props(tile)).transpose().map_err(err)?;
    if first.as_ref().is_some_and(|tile| tile.ispe.is_none()) {
        return Err(Error::Malformed("a grid tile declares no size (ispe)".into()));
    }
    let codec = first.as_ref().unwrap_or(props);
    let depth = codec.hvcc.as_ref().and_then(|_| props.bit_depth().or_else(|| codec.bit_depth()));
    depth.ok_or(heic_rs::Error::MissingBox("hvcC")).map_err(err)
}

#[cfg(feature = "decode")]
/// Most extent visits heic-rs may spend reconstructing the primary image's coded items; real
/// files need one per tile (plus a few for the rare derived item).
const MAX_ITEM_VISITS: usize = 4096;
#[cfg(feature = "decode")]
/// Deepest chain of items built from items we follow (heic-rs refuses beyond eight itself).
const MAX_ITEM_CHAIN: u32 = 8;

#[cfg(feature = "decode")]
/// Adds to `visits` the extents heic-rs would read to reconstruct `id`, following items built
/// from other items, and fails once that passes [`MAX_ITEM_VISITS`] or the chain is too deep.
fn item_visits(ctx: &Context<'_>, id: u32, depth: u32, visits: &mut usize) -> Result<(), Error> {
    use heic_rs::meta::iloc::Construction;
    if depth > MAX_ITEM_CHAIN {
        return Err(Error::Limit(format!("items built from items nest deeper than {MAX_ITEM_CHAIN} levels")));
    }
    let Some(loc) = ctx.meta.location(id) else { return Ok(()) };
    *visits = visits.saturating_add(loc.extents.len().max(1));
    if *visits > MAX_ITEM_VISITS {
        return Err(Error::Limit(format!("reconstructing the image takes over {MAX_ITEM_VISITS} item extent reads")));
    }
    if loc.construction == Construction::Item {
        for e in &loc.extents {
            if let Ok(source) = u32::try_from(e.index)
                && source != id
            {
                item_visits(ctx, source, depth + 1, visits)?;
            }
        }
    }
    Ok(())
}

#[cfg(feature = "decode")]
/// The primary image's EXIF (a TIFF structure, as in [`Decoded::exif`]) and XMP packet, read
/// from the container alone: no picture is decoded, so cataloguing a photo costs about a
/// [`probe`]. `(None, None)` for a file that carries neither. The packet is the first one that is
/// valid UTF-8; without a valid one there is none.
pub fn read_metadata(bytes: &[u8]) -> Result<(Option<Vec<u8>>, Option<String>), Error> {
    guarded(|| {
        census::cap(bytes)?;
        let ctx = Context::open(bytes).map_err(|e| match e {
            heic_rs::Error::MissingBox("meta") => Error::Unsupported(SEQUENCE),
            e => err(e),
        })?;
        check_lookups(&ctx)?;
        Ok(metadata(&ctx))
    })
}

#[cfg(feature = "decode")]
/// Decodes the primary image, with its metadata.
pub fn decode(bytes: &[u8], options: &Options) -> Result<Decoded, Error> {
    guarded(|| decode_unguarded(bytes, options).map(|(picture, data)| Decoded { data, ..picture }))
}

#[cfg(feature = "decode")]
/// [`decode`] for a caller that keeps pictures as bytes: the samples are written as bytes, so no
/// second buffer of the picture's size is needed to convert them.
pub fn decode_ne_bytes(bytes: &[u8], options: &Options) -> Result<DecodedNeBytes, Error> {
    let (picture, data) = guarded(|| decode_unguarded::<[u8; 2]>(bytes, options))?;
    let Decoded { width, height, has_alpha, bit_depth, data: _, colour, icc, exif, xmp } = picture;
    Ok(DecodedNeBytes { width, height, has_alpha, bit_depth, data: data.into_flattened(), colour, icc, exif, xmp })
}

#[cfg(feature = "decode")]
/// Decodes the smallest thumbnail image the file carries whose long edge is at least
/// `min_edge`, if any (iPhones store one of about 320 × 240). One whose coded data can't be read is
/// passed over for a larger one; when that is so for the eight smallest, the smallest one's error is
/// returned. One whose items or properties are over a limit is left out before its size is known, as if
/// the file didn't have it. Transforms are applied as for the primary image; the metadata (and, when the thumbnail
/// has no profile of its own, the ICC profile) are the primary image's.
pub fn decode_thumbnail(bytes: &[u8], min_edge: u32, options: &Options) -> Result<Option<Decoded>, Error> {
    decode_selected_thumbnail(bytes, min_edge, |_, _, _| Ok(*options))
}

#[cfg(feature = "decode")]
/// Like [`decode_thumbnail`], with a pixel budget for the selected thumbnail's own format.
///
/// `limit` sees the declared size and depth and the colour signal used for conversion, before
/// decoding any pixels. A thumbnail decodes to RGB even when the primary has alpha. For example,
/// a caller that expands PQ and HLG to floating point can return a smaller budget for transfers
/// 16 and 18. The smaller of the returned budget and [`Options::max_pixels`] applies.
///
/// The budget does not change which item wins. An over-budget item returns [`Error::Limit`].
/// If there is no matching thumbnail, the callback is not called.
pub fn decode_thumbnail_with_limit(
    bytes: &[u8],
    min_edge: u32,
    options: &Options,
    limit: impl FnOnce(Info, Colour) -> u64,
) -> Result<Option<Decoded>, Error> {
    decode_selected_thumbnail(bytes, min_edge, |ctx, id, tiles| {
        let props = ctx.props(id).map_err(err)?;
        let (coded_width, coded_height) = ctx.coded_size(id, &props).map_err(err)?;
        let (width, height) = orient::displayed_size(coded_width, coded_height, &props.transforms);
        let bit_depth = coded_depth(ctx, &props, tiles)?;
        let info = Info { width, height, coded_width, coded_height, bit_depth, has_alpha: false };
        let first = tiles.and_then(<[u32]>::first).map(|&tile| ctx.props(tile)).transpose().map_err(err)?;
        let signal = colour(&props, first.as_ref().unwrap_or(&props));
        Ok(Options { max_pixels: options.max_pixels.min(limit(info, signal)), ..*options })
    })
}

#[cfg(feature = "decode")]
fn decode_selected_thumbnail(
    bytes: &[u8],
    min_edge: u32,
    settings: impl FnOnce(&Context<'_>, u32, Option<&[u32]>) -> Result<Options, Error>,
) -> Result<Option<Decoded>, Error> {
    guarded(|| {
        census::cap(bytes)?;
        let ctx = Context::open(bytes).map_err(err)?;
        check_lookups(&ctx)?;
        let primary = ctx.meta.primary;
        // (long edge, item)
        let mut candidates: Vec<(u32, u32)> = Vec::new();
        let mut listed = std::collections::HashSet::new();
        // A thumbnail whose own reconstruction would cost too much is not a candidate; the visits
        // of all the candidates share one budget. Their properties and configurations are limited one
        // candidate at a time, so that one over the limit doesn't hide those listed after it, and all
        // together.
        let mut reads = PropertyReads::within(&ctx);
        let mut configs = Configurations::within(&ctx);
        let mut candidate_visits = 0_usize;
        for r in ctx.meta.refs.iter().filter(|r| r.kind == heic_rs::meta::iref::RefKind::Thmb && r.to.contains(&primary)) {
            if !listed.insert(r.from) {
                continue;
            }
            if !reads.budget.next_image() || !configs.budget.next_image() {
                break;
            }
            if item_visits(&ctx, r.from, 0, &mut candidate_visits).is_err() || reads.item(r.from).is_err() {
                continue;
            }
            let Ok(p) = ctx.props(r.from) else { continue };
            if configs.of_item(&p).is_err() {
                continue;
            }
            // A grid whose tile would fail the same check must not win and then fail in
            // `decode_item`, with no fallback to a larger valid thumbnail.
            let grid = match ctx.grid(r.from) {
                Ok(grid) => grid,
                // an unreadable grid fails in `decode_item` too: not a candidate
                Err(_) => continue,
            };
            if let Some((_, tiles)) = grid {
                // every reference is charged, repeats included, as `probe` charges the primary
                // image's; the properties are checked once per distinct tile
                let mut checked = std::collections::HashSet::new();
                let tiles_ok = tiles.iter().all(|&t| {
                    item_visits(&ctx, t, 0, &mut candidate_visits).is_ok()
                        && (!checked.insert(t) || (reads.item(t).is_ok() && ctx.props(t).is_ok_and(|tp| configs.of_item(&tp).is_ok())))
                });
                if !tiles_ok {
                    continue;
                }
            }
            let Ok((w, h)) = ctx.coded_size(r.from, &p) else { continue };
            let edge = w.max(h);
            if edge >= min_edge {
                candidates.push((edge, r.from));
            }
        }
        let readable = |id| match ctx.grid(id) {
            Ok(Some((_, tiles))) => first_with_coding(&ctx, &tiles).and_then(|tiles| check_coded_bytes(&ctx, &tiles)).is_ok(),
            Ok(None) => check_coded_bytes(&ctx, &[id]).is_ok(),
            Err(_) => false,
        };
        let Some(id) = smallest_readable(candidates, readable) else { return Ok(None) };
        // The same pre-scan as `probe`: the thumbnail's own descriptor and every tile reference
        // are counted before heic-rs rebuilds any of them.
        let mut visits = 0_usize;
        item_visits(&ctx, id, 0, &mut visits)?;
        let tiles = ctx.grid(id).map_err(err)?.map(|(_, tiles)| tiles);
        if let Some(tiles) = &tiles {
            for &tile in tiles {
                item_visits(&ctx, tile, 0, &mut visits)?;
            }
        }
        let options = settings(&ctx, id, tiles.as_deref())?;
        let (mut decoded, data) = decode_item(&ctx, id, &options, false)?;
        decoded.data = data;
        // `item_icc` rebuilds the primary grid's descriptor and reads properties: only when those are
        // within budgets of their own (the thumbnail path never counted them).
        if decoded.icc.is_none() && item_visits(&ctx, primary, 0, &mut 0).is_ok() {
            reads.budget = ReadBudget::within(&ctx);
            decoded.icc = item_icc(&mut reads, primary);
        }
        (decoded.exif, decoded.xmp) = metadata(&ctx);
        Ok(Some(decoded))
    })
}

#[cfg(feature = "decode")]
/// Most thumbnails whose coded data [`decode_thumbnail`] reads to choose one; a real file has one
/// or two.
const MAX_THUMBNAIL_READS: usize = 8;

#[cfg(feature = "decode")]
/// The first of the [`MAX_THUMBNAIL_READS`] smallest `candidates` (long edge, item) that is
/// `readable`. When none is, the smallest of all, so that decoding it reports what is wrong with it.
fn smallest_readable(mut candidates: Vec<(u32, u32)>, readable: impl Fn(u32) -> bool) -> Option<u32> {
    // Stable: of two with the same edge, the one listed first comes first.
    candidates.sort_by_key(|&(edge, _)| edge);
    let mut ids = candidates.iter().map(|&(_, id)| id).take(MAX_THUMBNAIL_READS);
    ids.find(|&id| readable(id)).or_else(|| candidates.first().map(|&(_, id)| id))
}

#[cfg(feature = "decode")]
/// An item's ICC profile; a grid whose own properties carry none takes its first tile's (as on
/// some iPhones). None when `reads` has no room for the properties.
fn item_icc(reads: &mut PropertyReads<'_, '_>, id: u32) -> Option<Vec<u8>> {
    let ctx = reads.ctx;
    reads.item(id).ok()?;
    let p = ctx.props(id).ok()?;
    let icc = p.icc.or_else(|| {
        let (_, tiles) = ctx.grid(id).ok()??;
        let first = *tiles.first()?;
        reads.item(first).ok()?;
        ctx.props(first).ok()?.icc
    });
    icc.map(<[u8]>::to_vec)
}

#[cfg(feature = "decode")]
/// The primary image as [`decode_item`] returns it, with its metadata.
fn decode_unguarded<T: Sample>(bytes: &[u8], options: &Options) -> Result<(Decoded, Vec<T>), Error> {
    // Refuses sequences with a clear message before anything else is read.
    probe_unguarded(bytes)?;
    let ctx = Context::open(bytes).map_err(err)?;
    let (mut decoded, data) = decode_item(&ctx, ctx.meta.primary, options, true)?;
    let (exif, xmp) = metadata(&ctx);
    decoded.exif = exif;
    decoded.xmp = xmp;
    Ok((decoded, data))
}

#[cfg(feature = "decode")]
/// Decodes one image item (a coded picture or a grid of them) to RGB(A), alpha included when
/// `with_alpha` and the item has an alpha auxiliary image. The samples are returned apart, and
/// [`Decoded::data`] is empty.
fn decode_item<T: Sample>(ctx: &Context<'_>, id: u32, options: &Options, with_alpha: bool) -> Result<(Decoded, Vec<T>), Error> {
    let p = ctx.props(id).map_err(err)?;
    // heic-rs 0.1.4 keeps every associated transform and its [`orient::apply`] allocates the
    // full picture again for each: a file could chain the repetition and multiply decode CPU
    // without changing any checked size. Real files carry at most one `clap`, `irot` and
    // `imir`, so refuse anything approaching [`MAX_TRANSFORMS`] (CodeRabbit #44).
    if p.transforms.len() > MAX_TRANSFORMS {
        return Err(Error::Limit(format!("the image carries {} transform properties, over the {MAX_TRANSFORMS}-property cap", p.transforms.len())));
    }
    let limit = options.max_pixels;
    // The declared sizes are refused before anything is decoded or allocated (an item without
    // `ispe` takes its size from its parameter sets, checked first).
    check_item_parameter_sets(&p)?;
    let (cw, ch) = ctx.coded_size(id, &p).map_err(err)?;
    heic_rs::image::check_pixels(cw, ch, limit).map_err(err)?;
    let (tw, th) = orient::displayed_size(cw, ch, &p.transforms);
    heic_rs::image::check_pixels(tw, th, limit).map_err(err)?;

    let coded = Coded::decode(ctx, id, &p, limit)?;
    let planes = coded.planes()?;
    let colour = colour(&p, &coded.first_props);
    let signal = ycc::Signal { matrix: colour.matrix, full_range: colour.full_range };
    let alpha_id = if with_alpha { ctx.alpha_item(id).map_err(err)? } else { None };
    let (w, h) = planes.size();
    // A grid's canvas dimensions come from its payload, not the checked `ispe` (CodeRabbit
    // #48): check the real one, before [`ycc::to_rgb16`] allocates for it.
    match (u32::try_from(w), u32::try_from(h)) {
        (Ok(wu), Ok(hu)) => {
            heic_rs::image::check_pixels(wu, hu, limit).map_err(err)?;
        }
        _ => return Err(Error::Limit(format!("the image canvas is {w}x{h}, beyond the {limit}-pixel limit"))),
    }
    // The transforms apply to the picture at its declared size, so the `clap` parity that
    // decides the upsampling is measured there, not on the coded picture.
    let (dw, dh) = (cw as usize, ch as usize);
    let mode = match options.chroma {
        Chroma::Apple => ycc::Upsampling::Sited,
        Chroma::Libheif if options.apply_transforms && orient::odd_crop(dw, dh, &p.transforms) => ycc::Upsampling::Bilinear,
        Chroma::Libheif => ycc::Upsampling::Nearest,
    };
    let data = ycc::to_rgb16(&planes, signal, alpha_id.is_some(), mode)?;
    let bit_depth = planes.bit_depth();
    let has_alpha = alpha_id.is_some();
    let mut img = orient::Pixels { width: w, height: h, ch: if has_alpha { 4 } else { 3 }, data };
    // A coded picture is a whole number of coding blocks and may be larger than the image the
    // container declares (Sony codes 1920 x 1080 as 1920 x 1088 and writes no SPS conformance
    // window). Crop to `ispe` before the alpha merge and the transforms, both of which are
    // defined on that size, so decoding agrees with [`probe`] instead of handing back the
    // encoder's padding.
    img = orient::to_declared(img, dw, dh)?;
    if let Some(aux) = alpha_id {
        let ap = ctx.props(aux).map_err(err)?;
        // Without `ispe` the size comes from the parameter sets, as for the picture.
        check_item_parameter_sets(&ap)?;
        // The alpha is a coded item of its own: it declares its own size and may pad it to whole
        // coding blocks differently from the picture. What has to agree is what the two declare,
        // not how either is coded; the padding comes off both the same way. Checked before the
        // alpha is decoded, so a mismatch costs nothing.
        if ctx.coded_size(aux, &ap).map_err(err)? != (cw, ch) {
            return Err(Error::Unsupported("an alpha image of a different size than the picture"));
        }
        let alpha = Coded::decode(ctx, aux, &ap, limit)?;
        let alpha_planes = alpha.planes()?;
        // `put_alpha` refuses a plane that does not cover the declared size.
        ycc::put_alpha(&alpha_planes, &mut img.data, dw).ok_or_else(|| Error::Malformed("the alpha image is incomplete".into()))?;
    }
    if options.apply_transforms {
        img = orient::apply(img, &p.transforms)?;
    }
    let decoded = Decoded {
        width: u32::try_from(img.width).map_err(|_| Error::Limit("image too wide".into()))?,
        height: u32::try_from(img.height).map_err(|_| Error::Limit("image too tall".into()))?,
        has_alpha,
        bit_depth,
        data: Vec::new(),
        colour,
        // A grid whose own properties carry no profile takes its tiles' (as on some iPhones).
        icc: p.icc.or(coded.first_props.icc).map(<[u8]>::to_vec),
        exif: None,
        xmp: None,
    };
    Ok((decoded, img.data))
}

#[cfg(feature = "decode")]
/// How many times `max_pixels` the coded pictures of one item may hold together: a grid's tiles
/// cover its canvas rounded up to whole tiles, so legitimate grids sit near 1.
const GRID_BUDGET: u64 = 2;

#[cfg(feature = "decode")]
/// The most transform properties (`clap`/`irot`/`imir`) one item may carry. Real files have at
/// most one of each, so anything approaching this is a reordered or hostile association list.
const MAX_TRANSFORMS: usize = 12;

#[cfg(feature = "decode")]
/// The most parameter sets one `hvcC` may carry: one per id H.265 allows (16 VPS, 16 SPS, 64 PPS).
/// heic-rs 0.1.4 replaces a repeated id by scanning every set kept so far, so more sets (repeats,
/// or ids past the standard's range) only make that collection quadratic.
const MAX_PARAMETER_SETS: usize = 16 + 16 + 64;
#[cfg(feature = "decode")]
/// Highest `pps_pic_parameter_set_id` H.265 allows (7.4.3.3.1).
const MAX_PPS_ID: u32 = 63;
#[cfg(feature = "decode")]
/// Most tile columns and rows a picture may have: H.265's level limits (Table A.8, levels 6 to
/// 6.2). heic-rs 0.1.4 builds its tile tables by walking the tile boundaries for every coding tree
/// block, so its work grows with blocks × tiles; these keep that a small multiple of the blocks.
const MAX_TILE_COLS: u32 = 20;
#[cfg(feature = "decode")]
const MAX_TILE_ROWS: u32 = 22;

#[cfg(feature = "decode")]
/// Refuses parameter sets that would make heic-rs's set collection or tile tables cost far more
/// than the picture: too many sets, a PPS id out of range, or more tiles than any level allows.
fn check_parameter_sets(sets: &[&[u8]]) -> Result<(), Error> {
    if sets.len() > MAX_PARAMETER_SETS {
        return Err(Error::Limit(format!("the hvcC record carries {} parameter sets, over the {MAX_PARAMETER_SETS}-set cap", sets.len())));
    }
    let layouts = vui::pps_layouts(sets).ok_or_else(|| Error::Malformed("unreadable picture parameter set".into()))?;
    for p in layouts {
        if p.id > MAX_PPS_ID {
            return Err(Error::Malformed(format!("picture parameter set id {} is out of range", p.id)));
        }
        if p.tile_cols > MAX_TILE_COLS || p.tile_rows > MAX_TILE_ROWS {
            return Err(Error::Limit(format!(
                "a picture of {} × {} tiles, over the {MAX_TILE_COLS} × {MAX_TILE_ROWS} H.265 allows",
                p.tile_cols, p.tile_rows
            )));
        }
    }
    Ok(())
}

#[cfg(feature = "decode")]
/// [`check_parameter_sets`] of a coded item's `hvcC`, if it has one.
fn check_item_parameter_sets(p: &ItemProps<'_>) -> Result<(), Error> {
    p.hvcc.as_ref().map_or(Ok(()), |h| check_parameter_sets(&h.parameter_sets()))
}

#[cfg(feature = "decode")]
/// What a coded item's picture is decoded from: items with equal codings hold the same picture.
#[derive(PartialEq, Eq, Hash)]
struct Coding {
    /// The construction method's number, and what it adds to every offset.
    method: u8,
    base: u64,
    /// Index, offset and length of each run of bytes.
    extents: Vec<(u64, u64, u64)>,
    /// The number [`Configurations`] gives the `hvcC`.
    config: Option<usize>,
}

#[cfg(feature = "decode")]
/// Bytes of one reading of an item's `hvcC`, and of its other properties, that don't count against a
/// [`ReadBudget`]: tiles share theirs, and real ones hold a few hundred bytes.
const ITEM_ALLOWANCE: usize = 4096;

#[cfg(feature = "decode")]
/// Most steps along the file's lists that looking up everything its references name may take. A grid of
/// 4000 tiles, about what the `iloc` limit leaves room for, takes some 48 million.
const MAX_LOOKUP_STEPS: usize = 1 << 28;

#[cfg(feature = "decode")]
/// Refuses a file whose items would take too long to look up: for every tile that a grid names,
/// repeats included, and every other reference, heic-rs may go over the lists of items, of references,
/// of locations and of the items that have properties.
fn check_lookups(ctx: &Context<'_>) -> Result<(), Error> {
    use heic_rs::meta::iref::RefKind;
    let named = |r: &heic_rs::meta::iref::ItemReference| if r.kind == RefKind::Dimg { r.to.len().max(1) } else { 1 };
    let lookups = ctx.meta.refs.iter().map(named).fold(0, usize::saturating_add);
    let meta = &ctx.meta;
    let listed = [meta.items.len(), meta.refs.len(), meta.locations.len(), meta.props.assoc.len()].into_iter().fold(0, usize::saturating_add);
    if lookups.saturating_mul(listed) > MAX_LOOKUP_STEPS {
        return Err(Error::Limit(format!("the references name {lookups} items in lists of {listed}, over {MAX_LOOKUP_STEPS} steps to look them up")));
    }
    Ok(())
}

#[cfg(feature = "decode")]
/// How many bytes of the file reading an image's items may go over, when items share properties and
/// each reads them again.
#[derive(Default)]
struct ReadBudget {
    /// What the image's items count for so far, over [`ITEM_ALLOWANCE`] each, and the most they may.
    bytes: usize,
    limit: usize,
    /// What the images before this one counted for ([`ReadBudget::next_image`]).
    earlier: usize,
}

#[cfg(feature = "decode")]
impl ReadBudget {
    /// An image's items together may count for no more bytes than the file `ctx` reads.
    fn within(ctx: &Context<'_>) -> ReadBudget {
        ReadBudget { limit: ctx.file.len(), ..ReadBudget::default() }
    }

    /// Starts another image, whose items have the whole limit again. False once the images before it
    /// counted for over [`MAX_THUMBNAIL_READS`] times the limit together.
    fn next_image(&mut self) -> bool {
        self.earlier = self.earlier.saturating_add(std::mem::take(&mut self.bytes));
        self.earlier <= self.limit.saturating_mul(MAX_THUMBNAIL_READS)
    }

    /// Counts one reading of an item, of `read` bytes. False when the image is over its limit.
    fn count(&mut self, read: usize) -> bool {
        self.bytes = self.bytes.saturating_add(read.saturating_sub(ITEM_ALLOWANCE));
        self.bytes <= self.limit
    }
}

#[cfg(feature = "decode")]
/// Counts what heic-rs goes over to gather the properties of each item, before it does. It goes over
/// a property again every time an item lists it: the string of an `auxC`, the bit depths of a `pixi`
/// and every `hvcC`, of which it keeps the last.
struct PropertyReads<'c, 'a> {
    ctx: &'c Context<'a>,
    /// Length of the string in each `auxC` of the file's property list, 0 for other properties.
    strings: Vec<usize>,
    budget: ReadBudget,
}

#[cfg(feature = "decode")]
impl<'c, 'a> PropertyReads<'c, 'a> {
    fn within(ctx: &'c Context<'a>) -> PropertyReads<'c, 'a> {
        let string = |b: &heic_rs::boxes::BoxHeader<'_>| {
            // After the version and flags, up to its NUL.
            let s = if b.is(b"auxC") { b.payload.get(4..).unwrap_or_default() } else { &[] };
            s.iter().position(|&c| c == 0).unwrap_or(s.len())
        };
        PropertyReads { ctx, strings: ctx.meta.props.boxes.iter().map(string).collect(), budget: ReadBudget::within(ctx) }
    }

    /// One reading of `id`'s properties. Its last `hvcC` is left to [`Configurations`], which counts
    /// what is read of its contents too.
    fn item(&mut self, id: u32) -> Result<(), Error> {
        self.read(id, false)
    }

    /// One reading of the properties of each distinct item of `ids`.
    fn items(&mut self, ids: &[u32]) -> Result<(), Error> {
        let mut seen = std::collections::HashSet::new();
        ids.iter().filter(|&&id| seen.insert(id)).try_for_each(|&id| self.item(id))
    }

    /// The readings that finding the alpha image of `id` takes: heic-rs reads the properties of an
    /// auxiliary image for every `auxl` reference to `id`, up to the first alpha image.
    fn alpha_search(&mut self, id: u32) -> Result<(), Error> {
        let ctx = self.ctx;
        for r in ctx.meta.refs.iter().filter(|r| r.kind == heic_rs::meta::iref::RefKind::Auxl && r.to.contains(&id)) {
            self.read(r.from, true)?;
            // The search also stops at properties that can't be read, and reports them.
            let other = ctx.props(r.from).is_ok_and(|p| p.auxc.is_none_or(|a| a.kind != heic_rs::props::simple::AuxKind::Alpha));
            if !other {
                break;
            }
        }
        Ok(())
    }

    fn read(&mut self, id: u32, last_config: bool) -> Result<(), Error> {
        /// The most bytes read of a `pixi`: version and flags, a count and that many depths.
        const MAX_PIXI: usize = 4 + 1 + 255;
        let props = &self.ctx.meta.props;
        let mut config_counts = last_config;
        let mut read = 0_usize;
        for &a in props.associations(id).iter().rev() {
            let Some(b) = props.resolve(a) else { continue };
            let contents = match &b.boxtype {
                b"hvcC" if std::mem::replace(&mut config_counts, true) => b.payload.len(),
                b"auxC" => self.strings.get(usize::from(a.index) - 1).copied().unwrap_or(0),
                b"pixi" => b.payload.len().min(MAX_PIXI),
                // Of fixed size, found without being read (a profile), or skipped.
                _ => 0,
            };
            // Each one has a header of eight bytes.
            read = read.saturating_add(contents).saturating_add(8);
        }
        let before = self.budget.bytes;
        if self.budget.count(read) {
            return Ok(());
        }
        // Refused, so it is not read: it takes nothing from the images after this one.
        self.budget.bytes = before;
        Err(Error::Limit(format!("the properties that the image's items list hold over the {} bytes of the file itself", self.budget.limit)))
    }
}

#[cfg(feature = "decode")]
/// Numbers `hvcC` configurations (NAL length size and parameter sets): equal ones get one number.
#[derive(Default)]
struct Configurations<'a> {
    /// By the address and length of each set, so that an `hvcC` many items share is checked and its
    /// bytes hashed once.
    of_place: std::collections::HashMap<(u8, Vec<(usize, usize)>), usize>,
    of_content: std::collections::HashMap<(u8, Vec<&'a [u8]>), usize>,
    budget: ReadBudget,
}

#[cfg(feature = "decode")]
impl<'a> Configurations<'a> {
    /// For images whose items together may hold no more configuration bytes than the file `ctx` reads.
    fn within(ctx: &Context<'_>) -> Configurations<'a> {
        Configurations { budget: ReadBudget::within(ctx), ..Configurations::default() }
    }

    /// The number of the item's `hvcC`, if it has one, refused as [`check_parameter_sets`] does.
    /// heic-rs goes over it again for every item, so each item's counts against the limit: the
    /// parameter sets, which the decoder reads, and the two bytes of every NAL unit's length. The
    /// contents of other NAL units are not read and don't count.
    fn of_item(&mut self, p: &ItemProps<'a>) -> Result<Option<usize>, Error> {
        use heic_rs::props::hvcc::{NAL_PPS, NAL_SPS, NAL_VPS};
        let Some(h) = &p.hvcc else { return Ok(None) };
        let len: usize = h
            .arrays
            .iter()
            .map(|a| {
                let read = matches!(a.nal_type, NAL_VPS | NAL_SPS | NAL_PPS);
                a.nals.iter().map(|n| 2 + if read { n.len() } else { 0 }).sum::<usize>()
            })
            .sum();
        if !self.budget.count(len) {
            return Err(Error::Limit(format!("the coded pictures' configurations hold over the {} bytes of the file itself", self.budget.limit)));
        }
        self.number(h.length_size, h.parameter_sets()).map(Some)
    }

    fn number(&mut self, length_size: u8, sets: Vec<&'a [u8]>) -> Result<usize, Error> {
        let place = (length_size, sets.iter().map(|s| (s.as_ptr().addr(), s.len())).collect());
        if let Some(&n) = self.of_place.get(&place) {
            return Ok(n);
        }
        check_parameter_sets(&sets)?;
        let next = self.of_content.len();
        let n = *self.of_content.entry((length_size, sets)).or_insert(next);
        self.of_place.insert(place, n);
        Ok(n)
    }
}

#[cfg(feature = "decode")]
/// `ids` with every item replaced by the first one that has the same [`Coding`]: writers may store a
/// repeated tile once and give each cell of the grid an item of its own. Refuses items whose
/// configurations together are over the limit of [`Configurations::within`].
fn first_with_coding(ctx: &Context<'_>, ids: &[u32]) -> Result<Vec<u32>, Error> {
    use heic_rs::meta::iloc::Construction;
    let mut of_item: std::collections::HashMap<u32, u32> = std::collections::HashMap::new();
    let mut of_coding: std::collections::HashMap<Coding, u32> = std::collections::HashMap::new();
    let mut configs = Configurations::within(ctx);
    let mut firsts = Vec::with_capacity(ids.len());
    for &id in ids {
        if let Some(&first) = of_item.get(&id) {
            firsts.push(first);
            continue;
        }
        let config = configs.of_item(&ctx.props(id).map_err(err)?)?;
        let first = match ctx.meta.location(id) {
            Some(loc) => {
                let coding = Coding {
                    method: match loc.construction {
                        Construction::File => 0,
                        Construction::Idat => 1,
                        Construction::Item => 2,
                    },
                    base: loc.base_offset,
                    extents: loc.extents.iter().map(|e| (e.index, e.offset, e.length)).collect(),
                    config,
                };
                *of_coding.entry(coding).or_insert(id)
            }
            None => id,
        };
        of_item.insert(id, first);
        firsts.push(first);
    }
    Ok(firsts)
}

#[cfg(feature = "decode")]
/// Refuses the coded items `ids` when the distinct ones together hold more bytes than the file:
/// items may name overlapping bytes of it.
fn check_coded_bytes(ctx: &Context<'_>, ids: &[u32]) -> Result<(), Error> {
    let mut seen = std::collections::HashSet::new();
    let mut coded = 0_usize;
    for &id in ids.iter().filter(|&&id| seen.insert(id)) {
        coded = coded.saturating_add(ctx.item_data(id).map_err(err)?.len());
        if coded > ctx.file.len() {
            return Err(Error::Limit(format!("the coded pictures hold {coded} bytes, over the {} bytes of the file itself", ctx.file.len())));
        }
    }
    Ok(())
}

#[cfg(feature = "decode")]
/// `decode_one` of every item of `ids`, in order, calling it once per distinct item (in parallel on
/// native targets) and cloning its result for the repeats.
fn each_once<T: Clone + Send>(ids: &[u32], decode_one: impl Fn(u32) -> Result<T, Error> + Sync) -> Result<Vec<T>, Error> {
    let mut distinct: Vec<u32> = Vec::new();
    // How many of `ids` still need each distinct item's result.
    let mut uses: Vec<usize> = Vec::new();
    let mut of_item: std::collections::HashMap<u32, usize> = std::collections::HashMap::new();
    let mut order: Vec<usize> = Vec::with_capacity(ids.len());
    for &id in ids {
        let n = *of_item.entry(id).or_insert(distinct.len());
        if n == distinct.len() {
            distinct.push(id);
            uses.push(0);
        }
        uses[n] += 1;
        order.push(n);
    }
    #[cfg(not(target_arch = "wasm32"))]
    let results: Result<Vec<Option<T>>, Error> = {
        use rayon::prelude::*;
        distinct.par_iter().map(|&id| decode_one(id).map(Some)).collect()
    };
    #[cfg(target_arch = "wasm32")]
    let results: Result<Vec<Option<T>>, Error> = distinct.iter().map(|&id| decode_one(id).map(Some)).collect();
    let mut results = results?;
    let missing = || Error::Malformed("a decoded picture is missing".into());
    order
        .into_iter()
        .map(|n| {
            uses[n] -= 1;
            // The last use takes the result, so a grid without repeats copies nothing.
            if uses[n] == 0 { results[n].take() } else { results[n].clone() }.ok_or_else(missing)
        })
        .collect()
}

#[cfg(feature = "decode")]
/// The decoded pictures of an item: one, or a grid's tiles in `dimg` order.
struct Coded<'a> {
    frames: Vec<Frame>,
    grid: Option<heic_rs::grid::Grid>,
    /// The properties of the first coded picture (the item itself, or the first tile): where the
    /// HEVC configuration and its VUI live.
    first_props: ItemProps<'a>,
    /// A failed 4:2:2 / 4:4:4 picture, for the error message.
    chroma_format: u8,
}

#[cfg(feature = "decode")]
impl<'a> Coded<'a> {
    fn decode(ctx: &Context<'a>, id: u32, p: &ItemProps<'a>, limit: u64) -> Result<Coded<'a>, Error> {
        let (grid, ids) = match ctx.grid(id).map_err(err)? {
            Some((g, tiles)) => (Some(g), tiles),
            None => (None, vec![id]),
        };
        let first = *ids.first().ok_or_else(|| Error::Malformed("grid lists no tiles".into()))?;
        let first_props = if first == id { p.clone() } else { ctx.props(first).map_err(err)? };
        let chroma_format = first_props.hvcc.as_ref().map_or(1, |c| c.chroma_format);
        let ids = first_with_coding(ctx, &ids)?;
        // #1518: the decoder allocates each picture at its SPS's uncropped size, which a
        // conformance window (or a slice picking another SPS) can make far larger than the
        // declared one, and a grid holds all its tiles at once. Both are refused before decoding.
        let mut total = 0u64;
        // A grid may list one tile thousands of times: each distinct tile is read and checked
        // once, so the work follows the file's items, not the grid's cell count.
        let mut largest_of: std::collections::HashMap<u32, u64> = std::collections::HashMap::new();
        for t in &ids {
            if let Some(largest) = largest_of.get(t) {
                total = total.saturating_add(*largest);
                continue;
            }
            let tp = ctx.props(*t).map_err(err)?;
            let hvcc = tp.hvcc.as_ref().ok_or(heic_rs::Error::MissingBox("hvcC")).map_err(err)?;
            check_parameter_sets(&hvcc.parameter_sets())?;
            let sizes = vui::coded_sizes(&hvcc.parameter_sets()).ok_or_else(|| Error::Malformed("unreadable sequence parameter set".into()))?;
            let mut largest = 0u64;
            for (w, h) in sizes {
                heic_rs::image::check_pixels(w, h, limit).map_err(err)?;
                largest = largest.max(u64::from(w) * u64::from(h));
            }
            largest_of.insert(*t, largest);
            total = total.saturating_add(largest);
        }
        if total > limit.saturating_mul(GRID_BUDGET) {
            return Err(Error::Limit(format!("the coded pictures hold {total} pixels, over the {limit}-pixel limit")));
        }
        // After the properties: an item that isn't HEVC-coded may have no data and is unsupported,
        // not malformed.
        check_coded_bytes(ctx, &ids)?;
        let decode_one = |t: u32| -> Result<Frame, Error> {
            let tp = ctx.props(t).map_err(err)?;
            let hvcc = tp.hvcc.as_ref().ok_or(heic_rs::Error::MissingBox("hvcC")).map_err(err)?;
            let data = ctx.item_data(t).map_err(err)?;
            let nals = hvcc.split_nals(&data).map_err(err)?;
            let params = hvcc.parameter_sets();
            if params.is_empty() {
                return Err(Error::Malformed("hvcC carries no parameter sets".into()));
            }
            let frame = heic_rs::hevc::decode_still(&params, &nals).map_err(err)?;
            frame.validate().map_err(err)?;
            heic_rs::image::check_pixels(frame.width, frame.height, limit).map_err(err)?;
            Ok(frame)
        };
        let frames = each_once(&ids, decode_one).map_err(|e| match e {
            Error::Malformed(_) if chroma_format >= 2 => Error::Unsupported(CHROMA_422_444),
            e => e,
        })?;
        Ok(Coded { frames, grid, first_props, chroma_format })
    }

    fn planes(&self) -> Result<ycc::Planes<'_>, Error> {
        match (&self.grid, self.frames.as_slice()) {
            (Some(g), tiles) => heic_rs::grid::Mosaic::new(g, tiles).map(ycc::Planes::Grid).map_err(err),
            (None, [frame]) => Ok(ycc::Planes::Picture(frame)),
            (None, _) => Err(Error::Malformed(format!("expected one coded picture (chroma format {})", self.chroma_format))),
        }
    }
}

#[cfg(feature = "decode")]
/// The colour description in force: `nclx` on the item (or, for a grid without one, on its
/// first tile), else the VUI of its (first) coded picture, else the H.265 defaults.
fn colour(p: &ItemProps<'_>, coded: &ItemProps<'_>) -> Colour {
    if let Some(n) = p.nclx.or(coded.nclx) {
        return Colour { primaries: n.primaries, transfer: n.transfer, matrix: n.matrix_code, full_range: n.range == Range::Full };
    }
    let s = coded.hvcc.as_ref().and_then(|c| vui::signal(&c.parameter_sets())).unwrap_or_default();
    Colour { primaries: s.primaries.into(), transfer: s.transfer.into(), matrix: s.matrix.into(), full_range: s.full_range }
}

#[cfg(feature = "decode")]
/// The primary image's EXIF (TIFF structure) and XMP packet. Metadata is a courtesy: a broken
/// metadata item never fails a decode whose pixels came out fine.
fn metadata(ctx: &Context<'_>) -> (Option<Vec<u8>>, Option<String>) {
    let id = ctx.meta.primary;
    // Metadata is best effort, so an item that would cost too much to rebuild is skipped, not an error.
    let mut visits = 0_usize;
    let cheap = ctx.exif_item(id).is_none_or(|item| item_visits(ctx, item, 0, &mut visits).is_ok());
    let exif = if cheap { ctx.exif(id).ok().flatten().map(<[u8]>::to_vec) } else { None };
    (exif, xmp_packet(ctx, &mut visits, MAX_XMP_SEARCH))
}

#[cfg(feature = "decode")]
/// The XMP search of [`metadata`] reads no further item once the items before it took this many
/// bytes to put together ([`item_bytes`]), those that failed included.
const MAX_XMP_SEARCH: usize = 64 << 20;

#[cfg(feature = "decode")]
/// Adds to `taken` the bytes heic-rs goes over to put item `id` together, up to the extent it fails
/// at, and gives the item's length, or `None` when it can't be read. Only for an item that
/// [`item_visits`] accepts, which bounds the extents and the chain of items built from items.
fn item_bytes(ctx: &Context<'_>, id: u32, taken: &mut usize) -> Option<usize> {
    use heic_rs::meta::iloc::Construction;
    let loc = ctx.meta.location(id)?;
    let mut len = 0_usize;
    for e in &loc.extents {
        let source = match loc.construction {
            Construction::File => ctx.file.len(),
            Construction::Idat => ctx.meta.idat?.len(),
            Construction::Item => item_bytes(ctx, u32::try_from(e.index).ok().filter(|&source| source != id)?, taken)?,
        };
        let start = usize::try_from(loc.base_offset.checked_add(e.offset)?).ok()?;
        let rest = source.checked_sub(start)?;
        // A length of 0 runs to the end.
        let part = match usize::try_from(e.length).ok()? {
            0 => rest,
            length => Some(length).filter(|&length| length <= rest)?,
        };
        len = len.saturating_add(part);
        // heic-rs refuses an item of several extents that is larger than the file, before it adds
        // the extent that is too much. Of another item's bytes it has made a copy by then.
        let too_large = loc.extents.len() > 1 && len > ctx.file.len();
        if !too_large || loc.construction == Construction::Item {
            *taken = taken.saturating_add(part);
        }
        if too_large {
            return None;
        }
    }
    (!loc.extents.is_empty()).then_some(len)
}

#[cfg(feature = "decode")]
/// The first XMP packet attached to the primary image that can be read and is valid UTF-8. The
/// items share the limit on `visits` ([`item_visits`]), and none is read once those before it took
/// `left` bytes ([`item_bytes`]).
fn xmp_packet(ctx: &Context<'_>, visits: &mut usize, mut left: usize) -> Option<String> {
    use heic_rs::meta::iref::RefKind;
    let id = ctx.meta.primary;
    let attached = ctx.meta.refs.iter().filter(|r| r.kind == RefKind::Cdsc && r.to.contains(&id)).map(|r| r.from);
    let is_xmp = |item: &u32| ctx.meta.item(*item).is_some_and(|i| i.item_type == *b"mime" && heic_rs::metadata::is_xmp(i.content_type));
    attached.filter(is_xmp).find_map(|item| {
        if left == 0 || item_visits(ctx, item, 0, visits).is_err() {
            return None;
        }
        // Counted first: an item can copy a long extent and then fail at a later one.
        let mut taken = 0_usize;
        let readable = item_bytes(ctx, item, &mut taken);
        left = left.saturating_sub(taken);
        readable?;
        let data = ctx.item_data(item).ok()?;
        Some(std::str::from_utf8(&data).ok()?.trim_end_matches('\0').to_owned())
    })
}

#[cfg(test)]
#[cfg(feature = "decode")]
mod tests_icc;
#[cfg(test)]
#[cfg(feature = "decode")]
mod tests_synthetic;

#[cfg(test)]
#[cfg(feature = "decode")]
mod tests {
    use super::*;

    /// Found by PhotoCraft's `decode_heif` fuzz target: a malformed box makes heic-rs 0.1.1 slice
    /// out of range (`boxes.rs:130`). It must be an error, not a crash.
    const HEIC_RS_BOX_PANIC: [u8; 72] = [
        0x00, 0x00, 0x00, 0x24, 0x66, 0x74, 0x79, 0x70, 0x68, 0x65, 0x69, 0x63, 0x00, 0x00, 0x00, 0x00, 0x6d, 0x69, 0x66, 0x31, 0x4d, 0x69, 0x50,
        0x72, 0x6d, 0x69, 0x61, 0x66, 0x4d, 0x69, 0x48, 0x42, 0x72, 0x02, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x6d, 0x65, 0x74, 0x61, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x10, 0x75, 0x75, 0x69, 0x64, 0x00, 0x00, 0x00, 0x00, 0x03, 0x08, 0x08, 0x08, 0x00, 0x03, 0x01, 0x03, 0x70,
        0x00, 0xa8, 0x00,
    ];

    #[test]
    fn a_heic_rs_panic_is_a_malformed_error() {
        for apply_transforms in [true, false] {
            let r = decode(&HEIC_RS_BOX_PANIC, &Options { apply_transforms, ..Default::default() });
            assert!(matches!(r, Err(Error::Malformed(_))), "{r:?}");
        }
    }

    /// A crate that enables the former feature name `testdata` gets `test-support`, and with it
    /// `craft_heif::testdata`. Without that, this test does not compile.
    #[test]
    #[cfg(feature = "testdata")]
    fn the_testdata_feature_turns_on_test_support() {
        const { assert!(cfg!(feature = "test-support"), "feature `testdata` must enable `test-support`") };
    }
}
