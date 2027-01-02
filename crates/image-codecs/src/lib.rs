//! `craft-image-codecs`: symmetric, depth- and metadata-preserving codecs for
//! flat raster image formats.
//!
//! * Every format we **write** we can also **read** (see
//!   [`ASYMMETRIC_EXCEPTIONS`] for the documented, feature-gated exception).
//! * Bit depth (8/16-bit integer, 16/32-bit float), ICC profiles and basic
//!   metadata (EXIF, XMP, DPI, text) are preserved where the format allows.
//! * [`caps`] declares per-format capabilities and [`fidelity_warnings`]
//!   tells the UI exactly what an export will lose.
//! * APIs use bytes or caller-provided readers, with no ambient filesystem access,
//!   and build for `wasm32-unknown-unknown`. Byte decoders enforce [`Limits`];
//!   `exr_stream` instead bounds metadata and one decoded compression block.

#![forbid(unsafe_code)]
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]

mod allocation;
pub mod apng;
pub mod bmp_probe;
pub mod cache;
pub mod cicp;
mod codecs;
#[cfg(feature = "cms")]
mod display;
mod error;
pub mod exif_color;
#[cfg(feature = "exr")]
pub mod exr_stream;
mod fidelity;
mod format;
mod image;
mod inspection;
pub mod jp2_probe;
pub mod jpeg_inks;
pub mod jpeg_probe;
pub mod jpeg_sef;
mod lab;
mod options;
pub mod orientation;
pub mod png_probe;
pub mod raw_metadata;
pub mod resolution;
pub mod resolution_probe;
pub mod source_settings;
pub mod tiff_probe;
pub mod web;
pub mod webp_probe;
pub use crate::allocation::{probe_allocation_size, probe_stored_size};
pub use crate::cicp::Cicp;
pub use crate::cicp::ContentLightLevel;
pub use crate::codecs::avif::{HDR_REFERENCE_WHITE_NITS, HdrTransfer, encode_avif_hdr, encode_avif_with_speed};
#[cfg(feature = "exr")]
pub use crate::codecs::exr_cryptomatte::{cryptomatte_id, cryptomatte_key, cryptomatte_preview_color};
pub use crate::codecs::gif_frames::{AnimationFrame, MAX_GIF_FRAMES};
#[cfg(feature = "iff")]
pub use crate::codecs::iff::hame::is_iff_hame;
pub use crate::codecs::jpeg::{jpeg_photoshop_resources, validate_jpeg_rgba8};
pub use crate::codecs::png::{
    PngDecodeRows, PngExtras, PngHeader, PngPalette, PngRestarts, PngRowSink, PngRows, PngSeekRows, SharedBytes,
    encode_indexed as encode_png_indexed, encode_indexed_with_icc as encode_png_indexed_with_icc, encode_pq as encode_png_pq,
    encode_rgba8 as encode_png_rgba8, palette as png_palette, stereo as png_stereo,
};
pub use crate::codecs::tiff::{
    PhotoshopTags as TiffPhotoshopTags, TiffBands, encode_plain_rgba16 as encode_tiff_plain_rgba16, photoshop_tags as tiff_photoshop_tags,
    writes_little_endian as tiff_writes_little_endian,
};
pub use crate::codecs::tiff_ifd::{ExtraSampleKind, InkSet, TiffDefaultPage, TiffInfo, TiffPage, TiffPageKind};
pub use crate::error::CodecError;
pub use crate::exif_color::{EXIF_COLOR_SPACE_SRGB, exif_color_space};
pub use crate::fidelity::{FidelityWarning, fidelity_warnings, fidelity_warnings_with};
pub use crate::format::{
    ASYMMETRIC_EXCEPTIONS, Detection, Format, FormatCaps, PrefixDetector, caps, detect, detect_prefix, from_extension, ftyp_brands,
};
pub use crate::image::{ChannelLayout, DecodeWarning, ExtraSample, Image, MAX_EXTRA_SAMPLES, Metadata, SampleType, convert_samples};
#[cfg(feature = "exr")]
pub use crate::image::{CryptomatteBuffer, CryptomatteLayer, DeepChannel, DeepImage, ExrChannelInfo, ExrPartInfo};
pub use crate::inspection::{RasterColorType, RasterInspection, ToneClass, classify_tone, embedded_icc, inspect_raster};
pub use crate::options::{
    DdsCompression, DdsOptions, DecodeOptions, DpxBits, EncodeOptions, ExrCompression, JpegFormat, JpegQuantisationTables, Limits, PngCompression,
    PngStereo, TIFF_PYRAMID_MIN, TiffCompression,
};
pub use crate::orientation::{OrientSteps, exif_orientation, upright_exif, upright_xmp};
pub use crate::resolution::{exif_resolution, export_exif, export_xmp, photoshop_resolution, xmp_resolution};
pub use crate::resolution_probe::{file_resolution, file_resolution_with};
pub use crate::source_settings::jpeg_quality;
#[cfg(feature = "webp")]
pub use crate::source_settings::{WebpEncoding, webp_encoding};
pub use half::f16;

#[cfg(feature = "dds")]
use crate::codecs::dds;
#[cfg(feature = "dicom")]
use crate::codecs::dicom;
#[cfg(feature = "dpx")]
use crate::codecs::dpx;
#[cfg(feature = "exr")]
use crate::codecs::exr;
#[cfg(feature = "fits")]
use crate::codecs::fits;
#[cfg(feature = "iff")]
use crate::codecs::iff;
#[cfg(feature = "jp2")]
use crate::codecs::jp2;
#[cfg(feature = "jpegls")]
use crate::codecs::jpegls;
#[cfg(feature = "pnm")]
use crate::codecs::pnm;
#[cfg(feature = "sgi")]
use crate::codecs::sgi;
#[cfg(feature = "sunraster")]
use crate::codecs::sunraster;
#[cfg(feature = "webp")]
use crate::codecs::webp;
#[cfg(feature = "xpm")]
use crate::codecs::xpm;
use crate::codecs::{bmp, heif, jpeg, jxl, pcx, png, tiff, tiff_ifd, via_image};

/// `$codec` in a build with the Cargo feature `$feature`, else the error naming that feature.
macro_rules! gated {
    ($feature:literal, $format:expr, $codec:expr) => {{
        #[cfg(feature = $feature)]
        let result = $codec;
        #[cfg(not(feature = $feature))]
        let result = Err(CodecError::feature_missing($format, $feature));
        result
    }};
}

/// The error for a format `caps` says this build can't handle: the missing feature when one is
/// the reason, else `reason`.
fn unavailable(format: Format, reason: &str) -> CodecError {
    match format::missing_feature(format) {
        Some(feature) => CodecError::feature_missing(format, feature),
        None => CodecError::unsupported(format, reason),
    }
}

/// Detect the format and decode with default [`Limits`].
pub fn decode(bytes: &[u8]) -> Result<Image, CodecError> {
    decode_with(bytes, &DecodeOptions::default())
}

/// Detect the format and decode.
pub fn decode_with(bytes: &[u8], opts: &DecodeOptions) -> Result<Image, CodecError> {
    let format = detect(bytes).ok_or(CodecError::UnknownFormat)?;
    decode_as_with(format, bytes, opts)
}

/// Read `reader` to its end, at most `max_bytes`, for [`decode_with`]. [`Limits`] bound the
/// decoded image; this bounds the encoded input, for example an opened file.
///
/// The read stops one byte past `max_bytes`, so a file that grows after its size was checked, or
/// a stream with no end, is not read further. Longer input fails with
/// [`std::io::ErrorKind::FileTooLarge`].
pub fn read_bounded(reader: impl std::io::Read, max_bytes: u64) -> std::io::Result<Vec<u8>> {
    use std::io::Read as _;
    let mut bytes = Vec::new();
    reader.take(max_bytes.saturating_add(1)).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > max_bytes {
        return Err(std::io::Error::new(std::io::ErrorKind::FileTooLarge, format!("the image input is longer than {max_bytes} bytes")));
    }
    Ok(bytes)
}

/// Decode as a specific format with default [`Limits`].
pub fn decode_as(format: Format, bytes: &[u8]) -> Result<Image, CodecError> {
    decode_as_with(format, bytes, &DecodeOptions::default())
}

/// Whether this is a browser build with the `web-lean` feature, which reads and writes only the
/// common web formats (PNG, JPEG, WebP, GIF and BMP) to keep the page small: [`caps`] reports the
/// others unreadable and unwritable, and decoding or encoding one is
/// [`CodecError::Unsupported`]. Always `false` on other targets.
pub const WEB_LEAN: bool = cfg!(all(target_arch = "wasm32", feature = "web-lean"));

/// The refusal for a format [`WEB_LEAN`] leaves out.
fn left_out(format: Format) -> CodecError {
    CodecError::unsupported(format, "not available in the browser version; open it in the desktop app")
}

/// Decode as a specific format.
pub fn decode_as_with(format: Format, bytes: &[u8], opts: &DecodeOptions) -> Result<Image, CodecError> {
    // HEIF without the `heif` feature: its decoder stub says what is missing from this build.
    if !caps(format).read && !matches!(format, Format::Heif | Format::Jxl) {
        return Err(unavailable(format, "decoding is not available for this format"));
    }
    let l = &opts.limits;
    let img = match format {
        Format::Png => png::decode(bytes, l),
        Format::Jpeg => jpeg::decode(bytes, l),
        Format::WebP => gated!("webp", format, webp::decode(bytes, l)),
        Format::Bmp => via_image::decode(format, bytes, l).map(|mut img| {
            img.meta.dpi = bmp::resolution(bytes);
            img
        }),
        Format::Gif => via_image::decode(format, bytes, l),
        // Every later arm is left out of a `web-lean` browser build.
        _ if WEB_LEAN => Err(left_out(format)),
        Format::Tiff => tiff::decode(bytes, l),
        Format::Pnm => gated!("pnm", format, pnm::decode(bytes, l)),
        Format::Pcx => pcx::decode(bytes, l),
        Format::Xpm => gated!("xpm", format, xpm::decode(bytes, l)),
        Format::Dds => gated!("dds", format, dds::decode(bytes, l)),
        Format::Fits => gated!("fits", format, fits::decode(bytes, l)),
        Format::Dpx => gated!("dpx", format, dpx::decode(bytes, l)),
        Format::Cineon => gated!("dpx", format, dpx::decode_cineon(bytes, l)),
        Format::Dicom => gated!("dicom", format, dicom::decode(bytes, l)),
        Format::Iff => gated!("iff", format, iff::decode(bytes, l)),
        Format::SunRaster => gated!("sunraster", format, sunraster::decode(bytes, l)),
        Format::Sgi => gated!("sgi", format, sgi::decode(bytes, l)),
        Format::JpegLs => gated!("jpegls", format, jpegls::decode(bytes, l)),
        Format::OpenExr => gated!("exr", format, exr::decode(bytes, l)),
        Format::Heif => heif::decode(bytes, l, opts.keep_orientation),
        Format::Jp2 => {
            #[cfg(feature = "jp2")]
            {
                jp2::decode(bytes, l)
            }
            #[cfg(not(feature = "jp2"))]
            {
                Err(CodecError::unsupported(format, "JPEG 2000 support requires the jp2 feature"))
            }
        }
        Format::Jxl => jxl::decode(bytes, l),
        #[cfg(all(feature = "avif-decode", not(target_arch = "wasm32")))]
        Format::Avif => codecs::avif_decode::decode(bytes, l, opts.keep_orientation),
        #[cfg(not(all(feature = "avif-decode", not(target_arch = "wasm32"))))]
        Format::Avif => via_image::decode(format, bytes, l),
        Format::Tga | Format::Ico | Format::Qoi | Format::Hdr => via_image::decode(format, bytes, l),
    }?;
    finish_format(format, bytes, img, opts)
}

/// Decode the stored IFF bitmap without interpreting a HAM-E marker.
///
/// Use this when ordinary ILBM pixels happen to match the entire trigger or
/// to inspect the original screen, including its palette lines. The result
/// contains the bitmap's displayed colors, not its raw indices. The usual
/// IFF format restrictions and allocation limits still apply.
#[cfg(feature = "iff")]
pub fn decode_iff_bitmap(bytes: &[u8], opts: &DecodeOptions) -> Result<Image, CodecError> {
    if WEB_LEAN {
        return Err(left_out(Format::Iff));
    }
    let img = iff::decode_with_hame(bytes, &opts.limits, false)?;
    finish_format(Format::Iff, bytes, img, opts)
}

/// Decode AVIF pixels and report their original AV1 bit depth (8, 10 or 12).
/// The returned image may use a wider sample type, particularly for linear HDR.
#[cfg(all(feature = "avif-decode", not(target_arch = "wasm32")))]
pub fn decode_avif_with_depth(bytes: &[u8], opts: &DecodeOptions) -> Result<(Image, u8), CodecError> {
    let (image, depth) = codecs::avif_decode::decode_with_depth(bytes, &opts.limits, opts.keep_orientation)?;
    Ok((finish_format(Format::Avif, bytes, image, opts)?, depth))
}

/// What [`decode_as_with`] does with a PNG decoded in steps by [`PngDecodeRows`] (`img` is its
/// output): the resolution from the metadata, the upright orientation and the final limit check,
/// so the result equals [`decode_as_with`]'s on the same file.
pub fn finish_png_decode(img: Image, opts: &DecodeOptions) -> Result<Image, CodecError> {
    match begin_png_finish(img, opts)? {
        PngFinish::Done(img) => Ok(*img),
        PngFinish::Orient(mut steps) => loop {
            if let Some(img) = steps.step(&mut || true)? {
                return Ok(img);
            }
        },
    }
}

/// Where [`begin_png_finish`] leaves a decoded PNG.
pub enum PngFinish {
    /// Finished: it was already upright (or the options keep the orientation).
    Done(Box<Image>),
    /// To be turned upright, a band of rows at a time, by driving these steps.
    Orient(Box<OrientSteps>),
}

/// [`finish_png_decode`] with the turning upright (orientations 2-8) left to the caller, in
/// bands it can pace: the resolution from the metadata and the limit checks are made here, and the
/// result of the steps equals what [`finish_png_decode`] returns.
pub fn begin_png_finish(mut img: Image, opts: &DecodeOptions) -> Result<PngFinish, CodecError> {
    if img.meta.dpi.is_none() {
        img.meta.dpi = resolution::from_metadata(img.meta.exif.as_deref(), img.meta.xmp.as_deref());
    }
    let o = img.meta.exif.as_deref().map_or(1, exif_orientation);
    let l = &opts.limits;
    // As `finish_decode` does: the final guard, then (turning 5-8 swaps the sides) the upright size.
    l.check(img.width(), img.height(), img.layout(), img.sample_type())?;
    if opts.keep_orientation || !(2..=8).contains(&o) {
        return Ok(PngFinish::Done(Box::new(img)));
    }
    if (5..=8).contains(&o) {
        l.check(img.height(), img.width(), img.layout(), img.sample_type())?;
    }
    Ok(PngFinish::Orient(Box::new(OrientSteps::new(img, o)?)))
}

/// The steps after a decoder of `format` has produced `img` from `bytes`.
fn finish_format(format: Format, bytes: &[u8], mut img: Image, opts: &DecodeOptions) -> Result<Image, CodecError> {
    // Without a resolution of the format's own (PNG pHYs, TIFF tags, JPEG's metadata), the
    // XMP or EXIF one counts, like Photoshop: a WebP, HEIF or PNG from a camera or phone
    // opens at its recorded resolution, not at the 72 ppi default.
    if img.meta.dpi.is_none() && format != Format::Tiff {
        img.meta.dpi = resolution::from_metadata(img.meta.exif.as_deref(), img.meta.xmp.as_deref());
    }
    // Turn the pixels upright, like Photoshop: a TIFF records it in the decoded page's own
    // directory, the others in their EXIF block. The metadata is rewritten to Orientation = 1
    // on the way. HEIF and AVIF keep it in their container, and their decoders have already
    // applied it.
    let o = match format {
        Format::Tiff => tiff::orientation(bytes, None),
        Format::Heif | Format::Avif => 1,
        #[cfg(feature = "dpx")]
        Format::Dpx => dpx::orientation(bytes),
        #[cfg(feature = "dpx")]
        Format::Cineon => dpx::cineon_orientation(bytes),
        _ => img.meta.exif.as_deref().map_or(1, exif_orientation),
    };
    finish_decode(img, o, opts)
}

/// Decodes a PNG a group of rows at a time, for a caller that builds its own pixel storage and
/// never needs the whole decoded image. `begin` gets the [`PngHeader`] once and returns whether to go on, then `rows(y0, data)`
/// gets whole rows `y0..` (`group` of them, fewer in the last call; native-endian) in final order, holding exactly the
/// samples [`decode`] would return. The result is the metadata, complete once the file is read.
///
/// `Ok(None)`, with no row delivered, means the rows can't be had in final order (an
/// interlaced or animated PNG) or `begin` returned false: use [`decode_as_with`]. Damaged files fail as [`decode_as_with`]
/// fails them, possibly after some rows. The limits are checked before the first row; the
/// orientation is not applied, so [`PngExtras::orientation`] other than 1 is for the caller to
/// handle (or to fall back to [`decode_as_with`], which turns the image upright).
pub fn decode_png_rows<E: From<CodecError>>(
    bytes: &[u8],
    opts: &DecodeOptions,
    group: u32,
    begin: &mut dyn FnMut(&PngHeader) -> Result<bool, E>,
    rows: &mut PngRowSink<'_, E>,
) -> Result<Option<PngExtras>, E> {
    png::decode_rows(bytes, &opts.limits, group, begin, rows)
}

/// The upright pixel size [`decode`] would return, read from the file's header and metadata without decoding
/// pixels, for PNG (its `eXIf` may follow the image data), JPEG, TIFF (the page [`decode`] opens), WebP, OpenEXR (flat), AVIF (with
/// `avif-decode`) and the GIF/BMP/TGA/ICO/QOI/HDR family. It runs the same header reads and size
/// checks as the decoder (default [`Limits`]) and swaps the size for an orientation of 5–8 (EXIF,
/// the TIFF page's own tag, or AVIF's container `clap` and `irot`), so wherever [`decode`]
/// succeeds the two agree. Other formats (and deep EXR) return [`CodecError::Unsupported`]:
/// decode those to learn their size.
pub fn probe_size(bytes: &[u8]) -> Result<(u32, u32), CodecError> {
    let format = detect(bytes).ok_or(CodecError::UnknownFormat)?;
    if !caps(format).read {
        return Err(unavailable(format, "decoding is not available for this format"));
    }
    let l = &Limits::default();
    let (w, h, exif) = match format {
        Format::Jpeg => jpeg::probe(bytes, l)?,
        Format::Png | Format::Tiff => {
            let (w, h, o) = if format == Format::Png { png::probe(bytes, l)? } else { tiff::probe(bytes, l)? };
            return Ok(if (5..=8).contains(&o) { (h, w) } else { (w, h) });
        }
        Format::WebP => gated!("webp", format, webp::probe(bytes, l))?,
        Format::OpenExr => gated!("exr", format, exr::probe(bytes, l).map(|(w, h)| (w, h, None)))?,
        #[cfg(all(feature = "avif-decode", not(target_arch = "wasm32")))]
        Format::Avif => codecs::avif_decode::probe(bytes, l).map(|(w, h)| (w, h, None))?,
        #[cfg(not(all(feature = "avif-decode", not(target_arch = "wasm32"))))]
        Format::Avif => via_image::probe(format, bytes, l)?,
        Format::Gif | Format::Bmp | Format::Tga | Format::Ico | Format::Qoi | Format::Hdr => via_image::probe(format, bytes, l)?,
        _ => return Err(CodecError::unsupported(format, "no header-only size probe")),
    };
    let o = exif.as_deref().map_or(1, exif_orientation);
    Ok(if (5..=8).contains(&o) { (h, w) } else { (w, h) })
}

/// Classify classic TIFF camera RAWs using LightCraft's historical bounded heuristic.
/// This compatibility policy differs from the decoder's own RAW rejection policy.
pub fn legacy_tiff_raw_hint(bytes: &[u8]) -> bool {
    tiff::legacy_camera_raw(bytes)
}

/// A JPEG's frame as its header declares it, read without decoding pixels: the stored size, the
/// layout [`decode`] returns, whether [`decode`] hands the file to its whole-coefficient
/// decoder (arithmetic-coded, lossless or 12-bit frames), whose working set is several times the
/// decoded image, and the coefficients it holds beside its output when it can't decode row by row.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct JpegInfo {
    pub width: u32,
    pub height: u32,
    pub layout: ChannelLayout,
    pub whole_coefficients: bool,
    /// Bytes of DCT coefficients [`decode`] holds at once beside its output when it can't turn
    /// the frame into rows as it reads: an 8-bit progressive frame (SOF2), whose scans refine
    /// every block in turn, or an 8-bit Huffman one (SOF0, SOF1) whose first scan lacks some of
    /// its components. Every block of every component at its own sampling, 64 16-bit values
    /// each; 0 for the frames it decodes a line of MCUs at a time.
    pub held_coefficients: u64,
}

/// [`JpegInfo`] of `bytes`; `None` without a readable frame of 1, 3 or 4 components.
pub fn jpeg_info(bytes: &[u8]) -> Option<JpegInfo> {
    jpeg::info(bytes)
}

/// Bytes of DCT coefficients to budget for a JPEG before decoding it: never less than
/// [`JpegInfo::held_coefficients`] nor than the whole-picture estimate of every progressive
/// frame header (SOF2, SOF6, SOF10, SOF14 at any precision, sampling clamped to 1..=4), and the
/// costliest frame at the first size read when the header can't be followed. 0 without a
/// readable frame. See the function body's rules for the precise charges.
pub fn jpeg_worst_case_coefficients(bytes: &[u8]) -> u64 {
    jpeg::worst_case_coefficients(bytes)
}

/// PCX's dimensions are available from its fixed-size header without decoding the RLE rows.
pub fn pcx_dimensions(bytes: &[u8]) -> Option<(u32, u32)> {
    codecs::pcx::dimensions(bytes)
}

/// The X11 color-name lookup used by XPM files, expressed as normalized sRGB.
#[cfg(feature = "xpm")]
pub fn xpm_named_color_rgb(name: &str) -> Option<[f32; 3]> {
    let rgb = codecs::xpm::exact_x11_name(name)?;
    Some(rgb.map(|channel| f32::from(channel) / 255.0))
}

pub use crate::codecs::jpeg::JpegBands;

/// The colour table of a GIF's first frame (its Local Color Table, else the Global one) and the
/// entry its Graphic Control Extension makes transparent, read without decoding pixels.
pub fn gif_palette(bytes: &[u8]) -> Option<(Vec<[u8; 3]>, Option<u8>)> {
    crate::codecs::gif_palette::palette(bytes)
}

/// Returns the embedded colour table for an indexed BMP, if it has one.
pub fn bmp_palette(bytes: &[u8]) -> Result<Option<Vec<[u8; 3]>>, CodecError> {
    via_image::bmp_palette(bytes)
}

/// Encodes `indices` (row-major, one byte per pixel) as an 8-bit palette BMP with the colour
/// table `palette` (1 to 256 entries). Used for Indexed Color documents; BMP has no transparency.
/// The header's resolution is left unset; [`encode_bmp_indexed_with_dpi`] writes one.
pub fn encode_bmp_indexed(width: u32, height: u32, indices: &[u8], palette: &[[u8; 3]]) -> Result<Vec<u8>, CodecError> {
    via_image::encode_bmp_indexed(width, height, indices, palette)
}

/// [`encode_bmp_indexed`] with the resolution `dpi` (pixels per inch, horizontal then vertical)
/// in the header's pixels per metre, as [`encode`] writes [`Metadata::dpi`] for a BMP. `None`, or
/// a resolution with no positive whole number of pixels per metre, leaves the fields unset.
pub fn encode_bmp_indexed_with_dpi(
    width: u32,
    height: u32,
    indices: &[u8],
    palette: &[[u8; 3]],
    dpi: Option<(f32, f32)>,
) -> Result<Vec<u8>, CodecError> {
    let mut bytes = via_image::encode_bmp_indexed(width, height, indices, palette)?;
    bmp::set_resolution(&mut bytes, dpi);
    Ok(bytes)
}

/// Lists the pages (image directories) of a TIFF or BigTIFF file without decoding pixels: the
/// main IFD chain and its SubIFDs, each with its size, kind (page, reduced-resolution copy or
/// mask) and storage. [`TiffInfo::default_page`] is the page [`decode`] opens.
pub fn tiff_info(bytes: &[u8]) -> Result<TiffInfo, CodecError> {
    tiff_ifd::tiff_info(bytes)
}

/// The page [`TiffInfo::default_page`] names, with its directory's offset: the first of the main
/// chain that has a size and is neither a reduced-resolution copy nor a mask. No directory after
/// that page is read. When [`tiff_info`] lists no such page, it is the first directory. An error
/// when the bytes are not a TIFF or the first directory cannot be read. This does not check that
/// [`decode`] can open the file: a camera raw file built on TIFF, which `decode` refuses, has a
/// default page too.
pub fn tiff_default_page(bytes: &[u8]) -> Result<TiffDefaultPage, CodecError> {
    tiff_ifd::default_page(bytes)
}

/// The resolution of the TIFF or BigTIFF directory at `ifd_offset` ([`TiffPage::ifd_offset`] or
/// [`TiffDefaultPage::ifd_offset`]) in pixels per inch, horizontal then vertical, along the stored
/// pixels' axes: what [`Metadata::dpi`] holds for that page when it is decoded with
/// [`DecodeOptions::keep_orientation`], before it is rounded to `f32`. An absent or unreadable
/// ResolutionUnit means inches, and an absent or unreadable YResolution takes the value of
/// XResolution. `None` when the directory or its XResolution cannot be read, when either value is not
/// positive and finite as an `f32`, or when the unit is not an absolute one.
pub fn tiff_directory_resolution(bytes: &[u8], ifd_offset: u64) -> Option<(f64, f64)> {
    let file = tiff_ifd::File::parse(bytes)?;
    tiff_ifd::resolution_of(&file, &file.ifd(ifd_offset)?)
}

/// Decodes page `page` (an index into [`tiff_info`]'s `pages`) of a TIFF or BigTIFF file,
/// applying that page's orientation unless `opts.keep_orientation`.
pub fn decode_tiff_page(bytes: &[u8], page: usize, opts: &DecodeOptions) -> Result<Image, CodecError> {
    let img = tiff::decode_page(bytes, Some(page), &opts.limits)?;
    finish_decode(img, tiff::orientation(bytes, Some(page)), opts)
}

/// Decodes every frame of a GIF (a still GIF yields one), each a full RGBA8 picture of the
/// logical screen with its delay. [`decode`] keeps the first frame only. See
/// [`MAX_GIF_FRAMES`] and `opts.limits` for what is refused.
pub fn decode_gif_frames(bytes: &[u8], opts: &DecodeOptions) -> Result<Vec<AnimationFrame>, CodecError> {
    crate::codecs::gif_frames::decode(bytes, opts)
}

/// Decodes every frame of a WebP (a still one yields one frame with a 0 delay, as [`decode`]
/// reads it), each a full picture of the canvas with its duration and the file's ICC profile.
/// [`decode`] keeps the first frame only. See [`MAX_GIF_FRAMES`] and `opts.limits` for what is
/// refused.
#[cfg(feature = "webp")]
pub fn decode_webp_frames(bytes: &[u8], opts: &DecodeOptions) -> Result<Vec<AnimationFrame>, CodecError> {
    match crate::codecs::webp::decode_frames(bytes, &opts.limits)? {
        Some(frames) => Ok(frames),
        None => Ok(vec![AnimationFrame { image: decode_as_with(Format::WebP, bytes, opts)?, delay_ms: 0 }]),
    }
}

/// Whether `bytes` is an animated WebP of more than one frame (which [`decode`] opens as its
/// first frame, with a warning, and [`decode_webp_frames`] reads whole).
#[cfg(feature = "webp")]
pub fn webp_is_animated(bytes: &[u8]) -> bool {
    crate::codecs::webp::is_animated(bytes)
}

/// Inspect declared source data which a flat decode and save cannot retain: additional frames,
/// TIFF pages, masks or unretained channels, ICO entries, DDS mip levels, slices, faces or arrays,
/// DPX elements and FITS HDU payloads.
/// Pixels are not decoded; derived TIFF thumbnails do not require preservation here.
/// Other formats return false; this does not establish preservation of other format-specific data.
/// A format whose codec this build leaves out is refused with [`CodecError::Unsupported`].
pub fn has_unretained_source_data(bytes: &[u8]) -> Result<bool, CodecError> {
    let detected = detect(bytes);
    if let Some(format) = detected {
        // Encoder-only builds cannot establish whether decoding would discard source data.
        // Keep this separate from missing_feature, which also controls write capabilities.
        let missing = match format {
            Format::Jxl if !cfg!(feature = "jxl") => Some("jxl"),
            Format::Heif if !cfg!(feature = "heif") => Some("heif"),
            Format::Avif if !cfg!(feature = "avif-decode") => Some("avif-decode"),
            Format::Avif if cfg!(target_arch = "wasm32") => {
                return Err(CodecError::unsupported(format, "AVIF decoding requires the avif-decode feature on a native target"));
            }
            _ => format::missing_feature(format),
        };
        if let Some(feature) = missing {
            return Err(CodecError::feature_missing(format, feature));
        }
    }
    match detected {
        Some(Format::Gif) => via_image::gif_has_more_frames(bytes).ok_or_else(|| CodecError::malformed(Format::Gif, "cannot inspect every frame")),
        Some(Format::Png) => png::has_additional_images(bytes),
        Some(Format::WebP) => gated!("webp", Format::WebP, Ok(webp_is_animated(bytes))),
        Some(Format::Tiff) => {
            let info = tiff_ifd::directories(&tiff_ifd::parse(bytes)?)?;
            if !info.complete {
                return Err(CodecError::malformed(Format::Tiff, "cannot inspect every source image directory"));
            }
            let retained = info.default_page();
            if info.pages.iter().enumerate().any(|(index, page)| Some(index) != retained && page.kind != TiffPageKind::ReducedResolution) {
                return Ok(true);
            }
            retained.and_then(|index| info.pages.get(index)).map_or(Ok(false), |page| tiff::has_unretained_samples(bytes, page.ifd_offset))
        }
        Some(Format::Ico) => {
            let count = bytes
                .get(4..6)
                .and_then(|b| <[u8; 2]>::try_from(b).ok())
                .ok_or_else(|| CodecError::malformed(Format::Ico, "truncated image count"))?;
            Ok(u16::from_le_bytes(count) > 1)
        }
        Some(Format::Dds) => gated!("dds", Format::Dds, dds::has_additional_images(bytes)),
        Some(Format::Dpx) => gated!("dpx", Format::Dpx, dpx::has_additional_images(bytes)),
        Some(Format::Fits) => gated!("fits", Format::Fits, fits::has_additional_images(bytes)),
        _ => Ok(false),
    }
}

/// The Orientation (1–8) of the page [`decode`] opens from a TIFF or BigTIFF file; 1 when it is
/// absent, malformed or out of range.
pub fn tiff_orientation(bytes: &[u8]) -> u16 {
    tiff::orientation(bytes, None)
}

/// The Orientation (1–8) of page `page` (an index into [`tiff_info`]'s `pages`); 1 when it is
/// absent, malformed or out of range, or the page does not exist.
pub fn tiff_page_orientation(bytes: &[u8], page: usize) -> u16 {
    tiff::orientation(bytes, Some(page))
}

/// The EXIF block (`Metadata::exif`) of a camera raw built on TIFF (NEF, ARW, CR2, DNG,
/// Panasonic RW2), for the image developed from it: IFD0's descriptive tags (make, model,
/// date…) and the Exif and GPS directories, as a TIFF opens with. Orientation is not part of
/// it, nor the Exif directory's pixel dimensions (the sensor's or the preview's size). When those
/// were all its Exif directory held, the block is IFD0's tags alone, so the camera's make and
/// model are still kept. `None` when the file is not built on a classic TIFF stream or has none
/// of these tags.
pub fn raw_exif(bytes: &[u8]) -> Option<Vec<u8>> {
    let dirs = crate::codecs::tiff_exif::read_raw(bytes).filter(|d| d.has_directories() || !d.ifd0.is_empty())?;
    Some(crate::codecs::tiff_exif::block(&dirs))
}

/// The limits check and the orientation, shared by every decoder.
fn finish_decode(img: Image, o: u16, opts: &DecodeOptions) -> Result<Image, CodecError> {
    let l = &opts.limits;
    // Final guard for decoders whose header we could not pre-inspect.
    l.check(img.width(), img.height(), img.layout(), img.sample_type())?;
    if opts.keep_orientation {
        return Ok(img);
    }
    // Orientations 5–8 swap width and height: with asymmetric limits a stored landscape
    // that fit can turn into a portrait that does not, so check the upright size too.
    if (5..=8).contains(&o) {
        l.check(img.height(), img.width(), img.layout(), img.sample_type())?;
    }
    img.oriented(o)
}

/// Lists the parts of an OpenEXR file without decoding pixels: header facts per part
/// (name, view, size, channels, deep/tiled), what a multi-part chooser — a Maya/Arnold
/// render writes one part per AOV — offers. The indices are what [`decode_exr_part`]
/// takes; [`decode_as_with`] opens the part with the highest [`ExrPartInfo::color_rank`].
#[cfg(feature = "exr")]
pub fn exr_info(bytes: &[u8], limits: &Limits) -> Result<Vec<ExrPartInfo>, CodecError> {
    exr::info(bytes, limits)
}

/// Decodes part `part` (an index into [`exr_info`]'s list) of an OpenEXR file.
/// Deep parts stay with [`decode_deep_exr`]; a file that has any is refused here.
#[cfg(feature = "exr")]
pub fn decode_exr_part(bytes: &[u8], part: usize, opts: &DecodeOptions) -> Result<Image, CodecError> {
    let img = exr::decode_part(bytes, part, &opts.limits)?;
    finish_decode(img, 1, opts)
}

/// Lists every Cryptomatte layer of an EXR file (specification 1.2: object/material IDs
/// with coverage, as written by Arnold, V-Ray, Redshift, Mantra/Karma and Cycles) from the
/// headers alone: name, metadata key, channels and the parsed embedded manifest. The
/// samples come from [`decode_cryptomatte`]; names hash to IDs with [`cryptomatte_id`].
#[cfg(feature = "exr")]
pub fn cryptomatte_layers(bytes: &[u8], limits: &Limits) -> Result<Vec<CryptomatteLayer>, CodecError> {
    codecs::exr_cryptomatte::layers(bytes, limits)
}

/// Decodes the samples of the Cryptomatte layer called `layer_name` (a
/// [`CryptomatteLayer::name`]): per pixel its (ID, coverage) pairs, coverage above zero,
/// sorted by descending coverage.
#[cfg(feature = "exr")]
pub fn decode_cryptomatte(bytes: &[u8], layer_name: &str, limits: &Limits) -> Result<CryptomatteBuffer, CodecError> {
    codecs::exr_cryptomatte::decode(bytes, layer_name, limits)
}

/// Decodes the named channels of one part (exact names as the file stores them, e.g.
/// `diffuse.R`) into an image: R/G/B (plus A when named) give Rgba, a lone Y gives Gray.
/// This renders a channel group without the part's other channels in the way.
#[cfg(feature = "exr")]
pub fn decode_exr_channels(bytes: &[u8], part: usize, names: &[&str], opts: &DecodeOptions) -> Result<Image, CodecError> {
    let img = exr::decode_channels(bytes, part, names, &opts.limits)?;
    finish_decode(img, 1, opts)
}

/// Deep OpenEXR samples (`deepscanline`/`deeptile`): the structured per-pixel sample lists
/// (colour, alpha and Z per sample), for callers that composite deep data themselves —
/// [`decode_as_with`] instead flattens a deep file into a normal [`Image`] with a
/// [`DecodeWarning::DeepFlattened`]. `Err(Unsupported)` when the file has no deep part.
#[cfg(feature = "exr")]
pub fn decode_deep_exr(bytes: &[u8], limits: &Limits) -> Result<DeepImage, CodecError> {
    codecs::exr::check_previews(bytes)?;
    let mut cur = std::io::Cursor::new(bytes);
    let meta = ::exr::meta::MetaData::read_from_buffered(&mut cur, false).map_err(|e| CodecError::malformed(Format::OpenExr, e))?;
    codecs::deep_exr::decode_deep(&meta, bytes, limits)
}

/// Encode `image` as `format`. Conversions follow the same plan that
/// [`fidelity_warnings_with`] reports; fatal conditions (unsupported
/// format, oversize image) return an error.
pub fn encode(image: &Image, format: Format, opts: &EncodeOptions) -> Result<Vec<u8>, CodecError> {
    let plan = encode_plan(image, format, opts)?;
    match format {
        Format::Png => png::encode(image, plan, opts),
        Format::Jpeg => jpeg::encode(image, plan, opts),
        Format::WebP => gated!("webp", format, webp::encode(image, plan, opts)),
        // The `image` crate leaves a BMP's resolution fields 0; Photoshop fills them in. They are
        // part of the header, not metadata, so they are written whatever `embed_metadata` says.
        Format::Bmp => via_image::encode(format, image, plan, opts).map(|mut bytes| {
            bmp::set_resolution(&mut bytes, image.meta.dpi);
            bytes
        }),
        Format::Gif => via_image::encode(format, image, plan, opts),
        // Every later arm is left out of a `web-lean` browser build.
        _ if WEB_LEAN => Err(left_out(format)),
        Format::Tiff => tiff::encode(image, plan, opts),
        Format::Pnm => gated!("pnm", format, pnm::encode(image, plan, opts)),
        Format::Pcx => Err(CodecError::unsupported(format, "PCX is import-only; save as PNG instead")),
        Format::Xpm => Err(CodecError::unsupported(format, "XPM is import-only; save as PNG instead")),
        Format::Dds => gated!("dds", format, dds::encode(image, plan, opts)),
        Format::Fits => gated!("fits", format, fits::encode(image, plan, opts)),
        Format::Dpx => gated!("dpx", format, dpx::encode(image, plan, opts)),
        Format::Cineon => gated!("dpx", format, dpx::encode_cineon(image, plan)),
        Format::Dicom => Err(CodecError::unsupported(format, "DICOM is import-only; save as TIFF or PNG instead")),
        Format::Iff => gated!("iff", format, iff::encode(image, plan)),
        Format::SunRaster => gated!("sunraster", format, sunraster::encode(image, plan)),
        Format::Sgi => gated!("sgi", format, sgi::encode(image, plan)),
        Format::JpegLs => gated!("jpegls", format, jpegls::encode(image, plan)),
        Format::OpenExr => gated!("exr", format, exr::encode(image, plan, opts)),
        Format::Heif => Err(CodecError::unsupported(format, "encoding is not available in this build")),
        Format::Jp2 => Err(CodecError::unsupported(format, "JPEG 2000 is import-only; save as PNG or TIFF instead")),
        Format::Jxl => gated!("jxl-encode", format, jxl::encode(image, plan)),
        Format::Tga | Format::Ico | Format::Qoi | Format::Hdr | Format::Avif => via_image::encode(format, image, plan, opts),
    }
}

fn encode_plan(image: &Image, format: Format, opts: &EncodeOptions) -> Result<fidelity::Plan, CodecError> {
    if !caps(format).write {
        return Err(match format {
            Format::Jxl if !cfg!(feature = "jxl-encode") => CodecError::feature_missing(format, "jxl-encode"),
            _ => unavailable(format, "encoding is not available in this build"),
        });
    }
    if image.width() == 0 || image.height() == 0 {
        return Err(CodecError::InvalidImage("cannot encode an empty image".into()));
    }
    if let Some((mw, mh)) = format.max_dimensions()
        && (image.width() > mw || image.height() > mh)
    {
        return Err(CodecError::encode(format, format!("dimensions exceed {mw}x{mh}")));
    }
    Ok(fidelity::plan(image, format, opts))
}

/// Encode into an open sink. PNG writes row bands directly. Other codecs use their existing
/// buffered encoders when their format needs a seekable sink or has no streaming implementation.
pub fn encode_to<W: std::io::Write + ?Sized>(out: &mut W, image: &Image, format: Format, opts: &EncodeOptions) -> Result<(), CodecError> {
    if format == Format::Png {
        return png::encode_to(out, image, encode_plan(image, format, opts)?, opts);
    }
    out.write_all(&encode(image, format, opts)?).map_err(|e| CodecError::encode(format, e))
}

/// A seekable file or cursor also lets OpenEXR backpatch offsets directly into the destination.
pub fn encode_to_seekable(
    out: &mut (impl std::io::Write + std::io::Seek),
    image: &Image,
    format: Format,
    opts: &EncodeOptions,
) -> Result<(), CodecError> {
    #[cfg(feature = "exr")]
    if format == Format::OpenExr {
        return exr::encode_to(out, image, encode_plan(image, format, opts)?, opts);
    }
    encode_to(out, image, format, opts)
}

#[cfg(test)]
mod writer_tests {
    use super::*;
    use std::io::{self, Write};
    struct Refuse(usize);
    impl Write for Refuse {
        fn write(&mut self, b: &[u8]) -> io::Result<usize> {
            if self.0 == 0 {
                return Err(io::Error::other("destination full"));
            }
            let n = self.0.min(b.len());
            self.0 -= n;
            Ok(n)
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }
    #[test]
    fn png_writer_preserves_samples_and_metadata_after_a_partial_sink_failure() {
        let mut im = Image::from_raw(
            257,
            515,
            ChannelLayout::Rgb,
            SampleType::U16,
            (0..257 * 515 * 3).flat_map(|i| (i as u16).wrapping_mul(193).to_ne_bytes()).collect(),
        )
        .unwrap();
        im.meta.dpi = Some((150.0, 200.0));
        im.meta.text.push(("Author".into(), "Test fixture".into()));
        let opts = EncodeOptions::default();
        assert!(encode_to(&mut Refuse(123), &im, Format::Png, &opts).is_err());
        for interlaced in [false, true] {
            let opts = EncodeOptions { png_interlaced: interlaced, ..Default::default() };
            let mut output = Vec::new();
            encode_to(&mut output, &im, Format::Png, &opts).unwrap();
            let decoded = decode(&output).unwrap();
            assert_eq!(decoded, decode(&encode(&im, Format::Png, &opts).unwrap()).unwrap());
            assert_eq!(decoded.data(), im.data());
        }
    }
    #[cfg(feature = "exr")]
    #[test]
    fn seekable_exr_preserves_float_planes_and_chromaticities() {
        let image = Image::from_raw(
            32,
            17,
            ChannelLayout::Rgb,
            SampleType::F32,
            (0..32 * 17 * 3).flat_map(|i| ((i as f32 - 100.0) / 5.5).to_ne_bytes()).collect(),
        )
        .unwrap();
        let opts = EncodeOptions { exr_chromaticities: Some([[0.64, 0.33], [0.30, 0.60], [0.15, 0.06], [0.3127, 0.3290]]), ..Default::default() };
        let reference = encode(&image, Format::OpenExr, &opts).unwrap();
        let mut short = vec![0; reference.len() / 2];
        assert!(encode_to_seekable(&mut io::Cursor::new(short.as_mut_slice()), &image, Format::OpenExr, &opts).is_err());
        let mut out = io::Cursor::new(Vec::new());
        out.write_all(b"prefix").unwrap();
        encode_to_seekable(&mut out, &image, Format::OpenExr, &opts).unwrap();
        let end = out.position() as usize;
        out.write_all(b"suffix").unwrap();
        let bytes = out.into_inner();
        assert!(bytes.starts_with(b"prefix"));
        assert_eq!(&bytes[end..], b"suffix");
        assert_eq!(decode(&bytes[6..end]).unwrap(), decode(&reference).unwrap());
        assert_eq!(&bytes[6..14], &reference[..8]);
        assert!(bytes[6..end].windows(b"chromaticities".len()).any(|v| v == b"chromaticities"));
    }
}
