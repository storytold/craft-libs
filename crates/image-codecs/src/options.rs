//! Decode limits and encode options.

use crate::error::CodecError;
use crate::image::{ChannelLayout, SampleType};

/// Decompression-bomb guards. Dimension checks precede pixel allocation;
/// metadata decoding checks its budget before growing decoded output.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limits {
    pub max_width: u32,
    pub max_height: u32,
    /// Maximum `width * height`.
    pub max_pixels: u64,
    /// Maximum bytes for the decoded pixel buffer (and passed on as the
    /// allocation budget to underlying decoders).
    /// PNG also applies this to the aggregate decoded text/XMP UTF-8 bytes,
    /// including keywords, separately from pixels. Animated WebP charges
    /// every retained frame's full pixel copy plus its own copy of the
    /// file's ICC profile against this budget. This is not a total RSS cap.
    pub max_alloc: u64,
}

impl Default for Limits {
    fn default() -> Self {
        // 2^30 pixels (e.g. 32768²) and, on 64-bit targets, 8 GiB: enough for the large
        // documents Photoshop users open (a 20000² RGBA 16-bit image is 3.2 GB). On 32-bit
        // targets (wasm32 has a 4 GiB address space shared with the document, history and
        // the decoder's own buffers) 1 GiB is the most one buffer can safely ask for.
        let max_alloc = if cfg!(target_pointer_width = "64") { 8 << 30 } else { 1 << 30 };
        Limits { max_width: 1 << 18, max_height: 1 << 18, max_pixels: 1 << 30, max_alloc }
    }
}

impl Limits {
    /// Construct explicit bounds for a caller-owned format adapter.
    pub const fn new(max_width: u32, max_height: u32, max_pixels: u64, max_alloc: u64) -> Self {
        Limits { max_width, max_height, max_pixels, max_alloc }
    }
    /// For a decoder that writes a band of rows at a time into the document's tiles instead of
    /// one buffer (TIFF, #8169): the largest document size, 300,000 px a side, on 64-bit
    /// targets, with `max_alloc` bounding each group of bands. 32-bit targets keep the
    /// [`Default`] limits: wasm32's 4 GiB address space can't hold a larger document anyway.
    pub fn banded() -> Self {
        let l = Limits::default();
        if cfg!(target_pointer_width = "64") { Limits { max_width: 300_000, max_height: 300_000, max_pixels: 300_000 * 300_000, ..l } } else { l }
    }

    /// Effectively unlimited (still bounded by `usize` overflow checks).
    pub fn none() -> Self {
        Limits { max_width: u32::MAX, max_height: u32::MAX, max_pixels: u64::MAX, max_alloc: u64::MAX }
    }

    /// Validate declared dimensions for an output buffer of the given layout
    /// and sample type.
    pub fn check(&self, width: u32, height: u32, layout: ChannelLayout, sample: SampleType) -> Result<(), CodecError> {
        self.check_bytes(width, height, (layout.channels() * sample.bytes()) as u64)
    }

    pub(crate) fn check_bytes(&self, width: u32, height: u32, bytes_per_pixel: u64) -> Result<(), CodecError> {
        self.check_size(width, height)?;
        let bytes = (width as u64 * height as u64).saturating_mul(bytes_per_pixel);
        if bytes > self.max_alloc {
            return Err(CodecError::LimitExceeded(format!("{bytes} bytes exceed max_alloc {}", self.max_alloc)));
        }
        if usize::try_from(bytes).is_err() {
            return Err(CodecError::LimitExceeded(format!("{bytes} bytes do not fit in memory")));
        }
        Ok(())
    }

    /// The dimension and pixel-count checks of [`Limits::check`], for a decoder that never holds
    /// the whole image in one buffer (`max_alloc` then bounds each piece it decodes).
    pub(crate) fn check_size(&self, width: u32, height: u32) -> Result<(), CodecError> {
        if width == 0 || height == 0 {
            return Err(CodecError::InvalidImage(format!("zero-sized image {width}x{height}")));
        }
        if width > self.max_width || height > self.max_height {
            return Err(CodecError::LimitExceeded(format!("dimensions {width}x{height} exceed max {}x{}", self.max_width, self.max_height)));
        }
        let pixels = width as u64 * height as u64;
        if pixels > self.max_pixels {
            return Err(CodecError::LimitExceeded(format!("{pixels} pixels exceed max {}", self.max_pixels)));
        }
        Ok(())
    }

    /// Decompression-bomb guard for formats that compress: refuse a file too small to hold
    /// `declared_bytes` of (stored, pre-expansion) image data, given that the compression
    /// never beats `max_ratio`:1. Called before the output buffer is allocated, so a
    /// header-only hostile file cannot make the decoder reserve gigabytes. A fixed 1 MiB of
    /// slack keeps tiny images and headers with large metadata unaffected.
    pub fn check_plausible(declared_bytes: u64, file_len: usize, max_ratio: u64) -> Result<(), CodecError> {
        let capacity = (file_len as u64).saturating_mul(max_ratio).saturating_add(1 << 20);
        if declared_bytes > capacity {
            return Err(CodecError::LimitExceeded(format!("a {file_len} byte file cannot hold {declared_bytes} bytes of image data")));
        }
        Ok(())
    }

    pub(crate) fn alloc_usize(&self) -> usize {
        usize::try_from(self.max_alloc).unwrap_or(usize::MAX)
    }
}

/// Options for [`crate::decode_with`].
#[derive(Debug, Clone, Default)]
pub struct DecodeOptions {
    pub limits: Limits,
    /// Keep the pixels as stored instead of applying the EXIF / TIFF
    /// orientation (by default they are turned upright and the metadata's
    /// orientation is rewritten to 1). JPEG XL ignores this: `craft-jxl` applies the codestream's
    /// orientation while rendering, so a JPEG XL image is always upright with orientation 1.
    pub keep_orientation: bool,
}

/// PNG zlib effort.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PngCompression {
    None,
    Fast,
    #[default]
    Default,
    Best,
}

/// How a PNG's `sTER` chunk pairs its two views (PNG Extensions 1.4.0, §3.6).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PngStereo {
    /// Side by side with the right-eye view first (cross-eyed viewing, mode 0).
    CrossFuse,
    /// Side by side with the left-eye view first (parallel viewing, mode 1).
    DivergingFuse,
}

impl PngStereo {
    /// The view for an `sTER` mode byte; reserved and unknown values are `None`.
    pub fn from_mode(mode: u8) -> Option<Self> {
        match mode {
            0 => Some(Self::CrossFuse),
            1 => Some(Self::DivergingFuse),
            _ => None,
        }
    }

    /// The `sTER` mode byte.
    pub fn mode(self) -> u8 {
        match self {
            Self::CrossFuse => 0,
            Self::DivergingFuse => 1,
        }
    }
}

/// TIFF strip compression. The default is none, as in Photoshop: uncompressed strips are the
/// only kind every TIFF reader opens (Deflate and the predictor are not baseline TIFF, #4484).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TiffCompression {
    #[default]
    None,
    Lzw,
    Deflate,
    PackBits,
}

/// JPEG scan layout: Photoshop's JPEG Options › Format Options.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum JpegFormat {
    /// Baseline ("Standard"): one sequential scan with the standard Huffman tables.
    #[default]
    Baseline,
    /// Baseline Optimized: one sequential scan with Huffman tables fitted to the image.
    Optimized,
    /// Progressive: the image refines over several scans as it loads.
    Progressive,
}

impl JpegFormat {
    /// `"baseline"`, `"optimized"` or `"progressive"`, as parameters and scripts spell it.
    pub fn name(self) -> &'static str {
        match self {
            JpegFormat::Baseline => "baseline",
            JpegFormat::Optimized => "optimized",
            JpegFormat::Progressive => "progressive",
        }
    }

    /// The inverse of [`Self::name`].
    pub fn parse(s: &str) -> Option<Self> {
        [JpegFormat::Baseline, JpegFormat::Optimized, JpegFormat::Progressive].into_iter().find(|f| f.name() == s)
    }
}

/// OpenEXR compression (lossless methods only).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ExrCompression {
    None,
    Rle,
    Zip1,
    #[default]
    Zip16,
    Piz,
}

/// Bits per sample of a DPX file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DpxBits {
    Bits8,
    Bits10,
    Bits12,
    Bits16,
}

impl DpxBits {
    /// `8`, `10`, `12` or `16` as [`DpxBits`]; any other number is `None`.
    pub fn from_bits(bits: u64) -> Option<Self> {
        match bits {
            8 => Some(DpxBits::Bits8),
            10 => Some(DpxBits::Bits10),
            12 => Some(DpxBits::Bits12),
            16 => Some(DpxBits::Bits16),
            _ => None,
        }
    }

    /// The bits per sample.
    pub fn bits(self) -> u8 {
        match self {
            DpxBits::Bits8 => 8,
            DpxBits::Bits10 => 10,
            DpxBits::Bits12 => 12,
            DpxBits::Bits16 => 16,
        }
    }
}

/// How a DDS texture stores its pixels and whether it carries a mip chain, from [`craft_dds`].
pub use craft_dds::{DdsCompression, DdsOptions};

/// The longer side, in pixels, at which a TIFF image pyramid stops: the last level written is
/// the first one no longer than this ([`EncodeOptions::tiff_pyramid`]).
pub const TIFF_PYRAMID_MIN: u32 = 64;

/// The JPEG quantisation tables a caller wants written, each in the natural (row) order the
/// Annex-K tables in `source_settings` are printed in: entry `y * 8 + x` is the coefficient in row
/// `y`, column `x`. The writer lays them out in the zig-zag order T.81 asks for inside the DQT
/// segment, and `source_settings`' reader hands them back in this same natural order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct JpegQuantisationTables {
    /// The luma table (DQT id 0).
    pub luma: [u8; 64],
    /// The chroma table (DQT id 1); a gray image uses only the luma table, and the writer still
    /// emits an id-1 chroma DQT that nothing in the file refers to.
    pub chroma: [u8; 64],
}

impl JpegQuantisationTables {
    /// The two tables with every entry at least 1: a 0 would leave a coefficient unrecoverable, and
    /// 255 is the most an 8-bit DQT entry holds, which a `u8` cannot pass.
    #[must_use]
    pub fn new(luma: [u8; 64], chroma: [u8; 64]) -> Self {
        JpegQuantisationTables { luma: luma.map(|v| v.max(1)), chroma: chroma.map(|v| v.max(1)) }
    }
}

/// Options for [`crate::encode`].
#[derive(Debug, Clone)]
pub struct EncodeOptions {
    /// JPEG quality 1..=100 (also AVIF quality when enabled).
    pub jpeg_quality: u8,
    /// The JPEG quantisation tables to write, in place of the ones the writer scales from
    /// [`Self::jpeg_quality`]. `None`, which every caller used before this option existed, keeps
    /// the quality-scaled Annex-K / mozjpeg tables; what the quality still decides is the entropy
    /// tables the writer picks.
    pub jpeg_quantisation_tables: Option<JpegQuantisationTables>,
    /// JPEG 4:2:0 chroma subsampling (`false` = 4:4:4).
    pub jpeg_chroma_subsampling: bool,
    /// JPEG scan layout (baseline, baseline optimized or progressive).
    pub jpeg_format: JpegFormat,
    /// Optional number of progressive JPEG scans (typically 3..=5). Ignored unless
    /// `jpeg_format` is [`JpegFormat::Progressive`].
    pub jpeg_progressive_scans: Option<u8>,
    pub png_compression: PngCompression,
    /// Write Adam7-interlaced PNG.
    pub png_interlaced: bool,
    /// Write an `sTER` chunk marking the image as a stereo pair (PNG Extensions 1.4.0, §3.6),
    /// so a stereo PNG keeps its mark when saved again (#6063).
    pub png_stereo: Option<PngStereo>,
    /// WebP: lossless (our VP8L encoder, see `codecs::vp8l`) or lossy (our VP8 encoder, see
    /// `codecs::vp8`) with [`Self::webp_quality`].
    pub webp_lossless: bool,
    /// Lossy WebP quality 0..=100 (the source application's scale; 75–85 is typical for photos).
    pub webp_quality: u8,
    pub tiff_compression: TiffCompression,
    /// Always write TIFF as BigTIFF (8-byte offsets). Without it a TIFF is written as BigTIFF
    /// only when it could pass the 4 GiB a classic TIFF can address.
    pub tiff_bigtiff: bool,
    /// TIFF: after the full image, write Photoshop's "Save Image Pyramid" levels: copies at half,
    /// a quarter, … of the size, each marked reduced-resolution (`NewSubfileType` 1), down to
    /// [`crate::TIFF_PYRAMID_MIN`] px on the longer side. Readers that don't know pyramids open
    /// the full image, which comes first.
    pub tiff_pyramid: bool,
    pub exr_compression: ExrCompression,
    /// OpenEXR `chromaticities` attribute (`[red, green, blue, white]` CIE xy), written into the
    /// image header when set.
    pub exr_chromaticities: Option<[[f32; 2]; 4]>,
    /// DPX bits per sample. `None` follows the image: 8 for 8-bit, 16 otherwise.
    pub dpx_bits: Option<DpxBits>,
    /// Optional deterministic seed for DICOM SOP Study, Series and Instance UIDs.
    ///
    /// `None` (the default) generates a fresh Study, Series and SOP Instance identity on each
    /// native encode call so separate captures never collide as duplicates; on `wasm32`, `None`
    /// returns an encode error because no host entropy source is assumed. Set `Some(seed)` to
    /// explicitly reproduce the same UIDs when re-encoding an existing instance (or on `wasm32`).
    ///
    /// The export is generic Secondary Capture pixels: it neither preserves clinical metadata nor
    /// de-identifies, and patient information visible in the pixels stays visible.
    pub dicom_uid_seed: Option<u128>,
    /// DDS compression and mip chain.
    pub dds: DdsOptions,
    /// Embed the ICC profile when the format supports it.
    pub embed_icc: bool,
    /// Embed EXIF, XMP and text when the format supports it. The resolution
    /// ([`Metadata::dpi`](crate::Metadata::dpi)) is written whenever it is `Some` and the format
    /// has a field for it (JPEG, PNG, TIFF), whatever this says; WebP, which only holds it in
    /// EXIF, follows this flag. Clearing `meta.dpi` leaves out only that field: with this flag on,
    /// the source EXIF and XMP are written with any resolution they record, and a TIFF's Photoshop
    /// image resources (which can hold one) are written either way.
    pub embed_metadata: bool,
}

impl Default for EncodeOptions {
    fn default() -> Self {
        EncodeOptions {
            jpeg_quality: 90,
            jpeg_quantisation_tables: None,
            jpeg_chroma_subsampling: true,
            jpeg_format: JpegFormat::Baseline,
            jpeg_progressive_scans: None,
            png_compression: PngCompression::Default,
            png_interlaced: false,
            png_stereo: None,
            webp_lossless: true,
            webp_quality: 80,
            tiff_compression: TiffCompression::None,
            tiff_bigtiff: false,
            tiff_pyramid: false,
            exr_compression: ExrCompression::Zip16,
            exr_chromaticities: None,
            dpx_bits: None,
            dicom_uid_seed: None,
            dds: DdsOptions::default(),
            embed_icc: true,
            embed_metadata: true,
        }
    }
}

/// An empty buffer with room for `len` elements, allocated fallibly: an allocation failure becomes
/// [`CodecError::LimitExceeded`] instead of aborting the process (which `catch_unwind` cannot
/// stop).
pub(crate) fn alloc_empty<T>(len: usize) -> Result<Vec<T>, CodecError> {
    let mut v = Vec::new();
    if !may_allocate() || v.try_reserve_exact(len).is_err() {
        return Err(CodecError::LimitExceeded(format!("cannot allocate {len} elements for the image")));
    }
    Ok(v)
}

/// A zero-filled buffer of `len` elements, allocated as [`alloc_empty`] does.
pub(crate) fn alloc_zeroed<T: Copy + Default>(len: usize) -> Result<Vec<T>, CodecError> {
    let mut v = alloc_empty(len)?;
    v.resize(len, T::default());
    Ok(v)
}

/// Asked before each allocation of [`alloc_empty`] and each growth of an encoder's output; tests
/// answer no to reach the error paths.
#[cfg(not(test))]
pub(crate) fn may_allocate() -> bool {
    true
}

#[cfg(test)]
pub(crate) use refusal::may_allocate;

/// Lets a test refuse this thread's allocations after the first few.
#[cfg(test)]
pub(crate) mod refusal {
    use std::cell::Cell;

    thread_local! {
        /// How many more allocations this thread may make; `None` refuses none.
        static ALLOWED: Cell<Option<usize>> = const { Cell::new(None) };
    }

    pub(crate) fn may_allocate() -> bool {
        match ALLOWED.get() {
            None => true,
            Some(left) => {
                ALLOWED.set(Some(left.saturating_sub(1)));
                left > 0
            }
        }
    }

    /// Runs `f` with this thread's checked allocations refused after the first `allowed`.
    pub(crate) fn after<R>(allowed: usize, f: impl FnOnce() -> R) -> R {
        ALLOWED.set(Some(allowed));
        let result = f();
        ALLOWED.set(None);
        result
    }

    /// How many checked allocations `f` makes before it succeeds. Every run that is refused one
    /// must end in the error for a failed allocation.
    pub(crate) fn count<R>(f: impl Fn() -> Result<R, crate::CodecError>) -> usize {
        for allowed in 0..1000 {
            match after(allowed, &f) {
                Ok(_) => return allowed,
                Err(crate::CodecError::LimitExceeded(m)) if m.starts_with("cannot allocate ") => {}
                Err(e) => panic!("allocation {allowed} refused: {e:?}"),
            }
        }
        panic!("still refused after 1000 allocations");
    }
}
