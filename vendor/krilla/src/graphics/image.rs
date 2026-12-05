//! Creating and using bitmap images.
//!
//! krilla allows you to add bitmap images to your PDF very easily.
//! The currently supported formats include
//! - PNG
//! - JPG
//! - GIF
//! - WEBP
//! - Custom image formats via [`CustomImage`]

use std::fmt::{Debug, Formatter};
use std::hash::{Hash, Hasher};
use std::io::{Cursor, Write};

use flate2::write::ZlibEncoder;
use flate2::Compression;
use std::ops::DerefMut;
use std::sync::Arc;

use pdf_writer::{Finish, Name, Ref};
use png::{BitDepth, ColorType, Transformations};
use zune_jpeg::zune_core::colorspace::ColorSpace;
use zune_jpeg::JpegDecoder;

use crate::chunk_container::ChunkContainer;
use crate::configure::ValidationError;
use crate::error::KrillaError;
use crate::graphics::color::device_n::DeviceNSpace;
use crate::graphics::color::DEVICE_GRAY;
use crate::graphics::color::{cmyk, luma, rgb, ColorSpace as PdfColorSpace, SpecialColorSpace};
use crate::graphics::icc::{GenericICCProfile, ICCBasedColorSpace, ICCProfile};
use crate::serialize::SerializeContext;
use crate::stream::{deflate_encode, FilterStream, FilterStreamBuilder, ImagePredictor};
use crate::util::{set_colorspace, Deferred, NameExt, SipHashable};
use crate::Data;

/// The number of bits per color component.
#[derive(Debug, Hash, Eq, PartialEq, Copy, Clone)]
pub enum BitsPerComponent {
    /// One bit per component: bilevel (1-bit) images, such as scanned line art. Each row
    /// starts on a byte boundary, most significant bit first; for a luma image 0 is black
    /// and 1 is white. A 1-bit image has no alpha channel.
    One,
    /// Eight bits per component.
    Eight,
    /// Sixteen bits per component.
    Sixteen,
}

impl BitsPerComponent {
    fn as_u8(&self) -> u8 {
        match self {
            BitsPerComponent::One => 1,
            BitsPerComponent::Eight => 8,
            BitsPerComponent::Sixteen => 16,
        }
    }
}

/// The color space of the image.
#[derive(Debug, Hash, Eq, PartialEq, Copy, Clone)]
pub enum ImageColorspace {
    /// The RGB color space.
    Rgb,
    /// The luma color space.
    Luma,
    /// The CMYK color space.
    Cmyk,
    /// The DeviceN color space that [`CustomImage::device_n_space`] returns: one sample per
    /// colorant, in the space's colorant order, 0 = no ink. Only for [`CustomImage`]; an ICC
    /// profile is ignored.
    DeviceN,
}

impl ImageColorspace {
    fn matches_icc_profile(&self, profile: &GenericICCProfile) -> bool {
        match self {
            ImageColorspace::Rgb => matches!(profile, GenericICCProfile::Rgb(_)),
            ImageColorspace::Luma => matches!(profile, GenericICCProfile::Luma(_)),
            ImageColorspace::Cmyk => matches!(profile, GenericICCProfile::Cmyk(_)),
            ImageColorspace::DeviceN => false,
        }
    }
}

impl TryFrom<ColorSpace> for ImageColorspace {
    type Error = ();

    fn try_from(value: ColorSpace) -> Result<Self, Self::Error> {
        match value {
            ColorSpace::RGB => Ok(ImageColorspace::Rgb),
            ColorSpace::RGBA => Ok(ImageColorspace::Rgb),
            ColorSpace::YCbCr => Ok(ImageColorspace::Rgb),
            ColorSpace::Luma => Ok(ImageColorspace::Luma),
            ColorSpace::LumaA => Ok(ImageColorspace::Luma),
            ColorSpace::YCCK => Ok(ImageColorspace::Cmyk),
            ColorSpace::CMYK => Ok(ImageColorspace::Cmyk),
            _ => Err(()),
        }
    }
}

/// Keep raw deflate as a fallback until the ASCII/filter serialization settings are known.
struct SampledPlane {
    raw: Vec<u8>,
    predicted: Option<(Vec<u8>, ImagePredictor)>,
}

impl SampledPlane {
    fn new(data: &[u8], width: u32, components: usize, bits: BitsPerComponent) -> Self {
        let raw = deflate_encode(data);
        let predicted = ImagePredictor::new(width, components, bits.as_u8()).and_then(|params| {
            png_up_encode(data, width, components, bits, raw.len().saturating_sub(1))
                .map(|encoded| (encoded, params))
        });
        Self { raw, predicted }
    }

    fn stream<'a>(
        &'a self,
        settings: &crate::SerializeSettings,
        writer_settings: pdf_writer::Settings,
    ) -> FilterStream<'a> {
        let predicted = self.predicted.as_ref().filter(|(data, params)| {
            let size = |len, predictor| {
                FilterStreamBuilder::image_stream_size(
                    len,
                    predictor,
                    settings.ascii_compatible,
                    writer_settings,
                )
            };
            match (size(data.len(), Some(*params)), size(self.raw.len(), None)) {
                (Some(predicted), Some(raw)) => predicted < raw,
                _ => false,
            }
        });
        let (data, predictor) = match predicted {
            Some((data, params)) => (data.as_slice(), Some(*params)),
            None => (self.raw.as_slice(), None),
        };
        FilterStreamBuilder::new_from_deflated_image(data, predictor).finish(settings)
    }
}

/// Optional output never grows beyond the raw compressed size. Allocation/compression failure
/// discards only this candidate, preserving the existing raw-deflate path and accepted inputs.
struct PredictionBuffer {
    data: Vec<u8>,
    limit: usize,
}

impl Write for PredictionBuffer {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        if self
            .data
            .len()
            .checked_add(bytes.len())
            .is_none_or(|len| len > self.limit)
        {
            return Err(std::io::Error::other("image prediction is not smaller"));
        }
        self.data
            .try_reserve(bytes.len())
            .map_err(|_| std::io::Error::other("image prediction allocation failed"))?;
        self.data.extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

fn png_up_encode(
    data: &[u8],
    width: u32,
    components: usize,
    bits: BitsPerComponent,
    limit: usize,
) -> Option<Vec<u8>> {
    // Whole bytes per row: a 1-bit row is padded to a byte, as PDF lays out samples.
    let row_len = usize::try_from(width)
        .ok()?
        .checked_mul(components)?
        .checked_mul(usize::from(bits.as_u8()))?
        .div_ceil(8);
    if row_len == 0 || data.len() <= row_len || !data.len().is_multiple_of(row_len) {
        return None;
    }
    let tagged_len = row_len.checked_add(1)?;
    let mut row = Vec::new();
    row.try_reserve_exact(tagged_len).ok()?;
    row.resize(tagged_len, 0);
    row[0] = 2; // PNG Up, including a zero previous row for the first row (PDF Predictor 12).
    let output = PredictionBuffer {
        data: Vec::new(),
        limit,
    };
    let mut encoder = ZlibEncoder::new(output, Compression::new(6));
    let mut previous: Option<&[u8]> = None;
    for current in data.chunks_exact(row_len) {
        for (index, &sample) in current.iter().enumerate() {
            row[index + 1] = sample.wrapping_sub(previous.map_or(0, |prior| prior[index]));
        }
        encoder.write_all(&row).ok()?;
        previous = Some(current);
    }
    encoder.finish().ok().map(|output| output.data)
}

struct SampledRepr {
    color_channel: SampledPlane,
    alpha_channel: Option<SampledPlane>,
    bits_per_component: BitsPerComponent,
}

struct JpegRepr {
    data: Data,
    bits_per_component: BitsPerComponent,
    invert_cmyk: bool,
}

enum Repr {
    Sampled(SampledRepr),
    Jpeg(JpegRepr),
}

impl Repr {
    fn bits_per_component(&self) -> BitsPerComponent {
        match self {
            Repr::Sampled(s) => s.bits_per_component,
            Repr::Jpeg(j) => j.bits_per_component,
        }
    }
}

/// A trait for custom images, which you can use if the
/// current methods provided by krilla (JPEG/PNG/WEBP/GIF) images
/// are not suitable for your own purpose.
///
/// Note that a struct implementing this trait should be cheap to
/// hash and clone, otherwise performance might be bad!
pub trait CustomImage: Hash + Clone + Send + Sync + 'static {
    /// Return the raw bytes of the color channel.
    fn color_channel(&self) -> &[u8];
    /// Return the raw bytes of the alpha channel, if available.
    fn alpha_channel(&self) -> Option<&[u8]>;
    /// Return the bits per component of the image.
    fn bits_per_component(&self) -> BitsPerComponent;
    /// Return the dimensions of the image.
    fn size(&self) -> (u32, u32);
    /// Return the ICC profile of the image, if available.
    fn icc_profile(&self) -> Option<&[u8]>;
    /// Return the color space of the image.
    fn color_space(&self) -> ImageColorspace;
    /// Return the DeviceN color space of the image. Required when [`Self::color_space`]
    /// returns [`ImageColorspace::DeviceN`], ignored otherwise.
    fn device_n_space(&self) -> Option<DeviceNSpace> {
        None
    }
}

struct ImageMetadata {
    size: (u32, u32),
    color_space: ImageColorspace,
    has_alpha: bool,
    bits_per_component: BitsPerComponent,
    icc: Option<GenericICCProfile>,
    /// The space of an [`ImageColorspace::DeviceN`] image.
    device_n: Option<DeviceNSpace>,
}

impl ImageMetadata {
    fn num_components(&self) -> usize {
        match self.color_space {
            ImageColorspace::Luma => 1,
            ImageColorspace::Rgb => 3,
            ImageColorspace::Cmyk => 4,
            ImageColorspace::DeviceN => self.device_n.as_ref().map_or(0, |s| s.colorants().len()),
        }
    }
}

struct ImageRepr {
    inner: Deferred<Result<Repr, String>>,
    metadata: ImageMetadata,
    sip: u128,
    interpolate: bool,
}

impl ImageRepr {
    fn size(&self) -> (u32, u32) {
        self.metadata.size
    }

    fn icc(&self) -> Option<GenericICCProfile> {
        self.metadata.icc.clone()
    }

    fn color_space(&self) -> ImageColorspace {
        self.metadata.color_space
    }
}

impl Debug for ImageRepr {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        write!(f, "ImageRepr {{..}}")
    }
}

impl Hash for ImageRepr {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.sip.hash(state);
    }
}

impl PartialEq for ImageRepr {
    fn eq(&self, other: &Self) -> bool {
        self.sip == other.sip
    }
}

impl Eq for ImageRepr {}

/// A bitmap image.
///
/// This type is cheap to hash and clone, but expensive to create.
#[derive(Debug, Hash, Eq, PartialEq, Clone)]
pub struct Image(Arc<ImageRepr>);

impl Image {
    /// Create a new bitmap image from a `.png` file.
    pub fn from_png(data: Data, interpolate: bool) -> Result<Image, String> {
        let hash = data.as_ref().sip_hash();
        let metadata = png_metadata(data.as_ref())?;

        Ok(Self(Arc::new(ImageRepr {
            inner: Deferred::new(move || decode_png(data.as_ref())),
            metadata,
            sip: hash,
            interpolate,
        })))
    }

    /// Create a new bitmap image from a `.jpg` file.
    pub fn from_jpeg(data: Data, interpolate: bool) -> Result<Image, String> {
        let hash = data.as_ref().sip_hash();
        let metadata = jpeg_metadata(data.as_ref())?;

        Ok(Self(Arc::new(ImageRepr {
            inner: Deferred::new(move || decode_jpeg(data)),
            metadata,
            sip: hash,
            interpolate,
        })))
    }

    /// Create a new bitmap image from a `.jpg` file with custom ICC profile.
    #[doc(hidden)]
    pub fn from_jpeg_with_icc(
        data: Data,
        icc_profile: Option<Data>,
        interpolate: bool,
    ) -> Result<Image, String> {
        let hash = data.as_ref().sip_hash();
        let mut metadata = jpeg_metadata(data.as_ref())?;
        let icc_profile =
            icc_profile.and_then(|d| get_icc_profile_type(d.as_ref(), metadata.color_space));
        metadata.icc = icc_profile;

        Ok(Self(Arc::new(ImageRepr {
            inner: Deferred::new(move || decode_jpeg(data)),
            metadata,
            sip: hash,
            interpolate,
        })))
    }

    /// Create a new bitmap image from a `.gif` file.
    pub fn from_gif(data: Data, interpolate: bool) -> Result<Image, String> {
        let hash = data.as_ref().sip_hash();
        let metadata = gif_metadata(data.as_ref())?;

        Ok(Self(Arc::new(ImageRepr {
            inner: Deferred::new(move || decode_gif(data)),
            metadata,
            sip: hash,
            interpolate,
        })))
    }

    /// Create a new bitmap image from a `.webp` file.
    ///
    /// Returns `None` if krilla was unable to parse the file.
    pub fn from_webp(data: Data, interpolate: bool) -> Result<Image, String> {
        let hash = data.as_ref().sip_hash();
        let metadata = webp_metadata(data.as_ref())?;

        Ok(Self(Arc::new(ImageRepr {
            inner: Deferred::new(move || decode_webp(data)),
            metadata,
            sip: hash,
            interpolate,
        })))
    }

    /// Create a new image from a custom image.
    ///
    /// Returns an error if the dimensions of the image and the length of the
    /// data don't match.
    pub fn from_custom<T: CustomImage>(image: T, interpolate: bool) -> Result<Image, String> {
        let hash = (image.clone(), interpolate).sip_hash();
        let mut metadata = ImageMetadata {
            size: image.size(),
            color_space: image.color_space(),
            has_alpha: image.alpha_channel().is_some(),
            bits_per_component: image.bits_per_component(),
            icc: image
                .icc_profile()
                .and_then(|d| get_icc_profile_type(d, image.color_space())),
            device_n: None,
        };
        if metadata.color_space == ImageColorspace::DeviceN {
            metadata.device_n = Some(
                image
                    .device_n_space()
                    .ok_or("DeviceN image without a DeviceN space")?,
            );
        }

        // Checked: 32 DeviceN components at 16 bits overflow `u32` at about 67 megapixels.
        let (width, height) = metadata.size;
        let (alpha_channel_len, color_channel_len) = if image.bits_per_component()
            == BitsPerComponent::One
        {
            if image.alpha_channel().is_some() {
                return Err("a 1-bit image can't have an alpha channel".to_string());
            }
            // Rows are padded to whole bytes.
            let row = usize::try_from(width)
                .ok()
                .and_then(|w| w.checked_mul(metadata.num_components()))
                .map(|bits| bits.div_ceil(8))
                .ok_or("image dimensions are too large")?;
            let len = usize::try_from(height)
                .ok()
                .and_then(|h| h.checked_mul(row))
                .ok_or("image dimensions are too large")?;
            (0, len)
        } else {
            let bytes_per_component = usize::from(image.bits_per_component().as_u8() / 8);
            let alpha_channel_len = usize::try_from(width)
                .ok()
                .zip(usize::try_from(height).ok())
                .and_then(|(w, h)| w.checked_mul(h)?.checked_mul(bytes_per_component))
                .ok_or("image dimensions are too large")?;
            let color_channel_len = alpha_channel_len
                .checked_mul(metadata.num_components())
                .ok_or("image dimensions are too large")?;
            (alpha_channel_len, color_channel_len)
        };
        if image.color_channel().len() != color_channel_len {
            return Err("color channel length doesn't match the image dimensions".to_string());
        }
        if image
            .alpha_channel()
            .is_some_and(|alpha| alpha.len() != alpha_channel_len)
        {
            return Err("alpha channel length doesn't match the image dimensions".to_string());
        }

        let components = metadata.num_components();
        Ok(Self(Arc::new(ImageRepr {
            inner: Deferred::new(move || {
                let color_channel = image.color_channel();

                Ok(Repr::Sampled(SampledRepr {
                    color_channel: SampledPlane::new(
                        color_channel,
                        width,
                        components,
                        image.bits_per_component(),
                    ),
                    alpha_channel: image
                        .alpha_channel()
                        .map(|data| SampledPlane::new(data, width, 1, image.bits_per_component())),
                    bits_per_component: image.bits_per_component(),
                }))
            }),
            metadata,
            sip: hash,
            interpolate,
        })))
    }

    /// Create a new RGB image from raw RGBA pixels.
    pub fn from_rgba8(data: Vec<u8>, width: u32, height: u32) -> Self {
        let hash = data.sip_hash();
        let metadata = ImageMetadata {
            has_alpha: true,
            size: (width, height),
            bits_per_component: BitsPerComponent::Eight,
            color_space: ImageColorspace::Rgb,
            icc: None,
            device_n: None,
        };

        Self(Arc::new(ImageRepr {
            inner: Deferred::new(move || {
                let (color_channel, alpha_channel, bits_per_component) =
                    handle_u8_image(&data, ColorSpace::RGBA, width)?;

                Ok(Repr::Sampled(SampledRepr {
                    color_channel,
                    alpha_channel,
                    bits_per_component,
                }))
            }),
            metadata,
            sip: hash,
            interpolate: false,
        }))
    }

    /// Return the size of the image.
    pub fn size(&self) -> (u32, u32) {
        self.0.size()
    }

    fn icc(&self) -> Option<GenericICCProfile> {
        self.0.icc()
    }

    fn color_space(&self) -> ImageColorspace {
        self.0.color_space()
    }

    pub(crate) fn serialize(
        self,
        sc: &mut SerializeContext,
        chunk_container: &mut ChunkContainer,
        root_ref: Ref,
    ) {
        let soft_mask_id = self.0.metadata.has_alpha.then(|| {
            sc.register_validation_error(ValidationError::Transparency(sc.location));
            sc.mark_transparent(root_ref);
            sc.new_ref()
        });

        let icc_ref = self.icc().and_then(|ic| {
            if sc
                .serialize_settings()
                .pdf_version()
                .supports_icc(ic.metadata())
                && self.color_space().matches_icc_profile(&ic)
            {
                let ref_ = match ic {
                    GenericICCProfile::Luma(l) => {
                        sc.register_cacheable(chunk_container, ICCBasedColorSpace(l))
                    }
                    GenericICCProfile::Rgb(r) => {
                        sc.register_cacheable(chunk_container, ICCBasedColorSpace(r))
                    }
                    GenericICCProfile::Cmyk(c) => {
                        sc.register_cacheable(chunk_container, ICCBasedColorSpace(c))
                    }
                };

                Some(ref_)
            } else {
                // Don't embed ICC profiles from images if the current
                // PDF version does not support it.
                None
            }
        });

        if self.0.interpolate {
            sc.register_validation_error(ValidationError::ImageInterpolation(sc.location));
        }

        let serialize_settings = sc.serialize_settings().clone();

        let cs = {
            let cs = match self.color_space() {
                ImageColorspace::Rgb => {
                    rgb::color_space(sc.serialize_settings().no_device_cs).into()
                }
                ImageColorspace::Luma => {
                    luma::color_space(sc.serialize_settings().no_device_cs).into()
                }
                ImageColorspace::Cmyk => match cmyk::color_space(&sc.serialize_settings()) {
                    None => {
                        sc.register_validation_error(ValidationError::MissingCMYKProfile);
                        crate::color::DeviceColorSpace::Cmyk.into()
                    }
                    Some(cs) => cs.into(),
                },
                ImageColorspace::DeviceN => match &self.0.metadata.device_n {
                    Some(space) => {
                        PdfColorSpace::Special(SpecialColorSpace::DeviceN(space.clone()))
                    }
                    // `from_custom` refuses a DeviceN image without a space.
                    None => luma::color_space(sc.serialize_settings().no_device_cs).into(),
                },
            };

            sc.register_colorspace(chunk_container, cs)
        };

        let supports_bit_depth = sc
            .serialize_settings()
            .configuration
            .version()
            .supports_bit_depth(self.0.metadata.bits_per_component);
        let location = sc.location;
        let mut chunk = sc.new_chunk();
        let writer_settings = sc.chunk_settings();

        let chunk = Deferred::new(move || {
            if !supports_bit_depth {
                return Err(KrillaError::SixteenBitImage(self.clone(), location));
            }

            let repr = self
                .0
                .inner
                .wait()
                .as_ref()
                .map_err(|e| KrillaError::Image(self.clone(), location, e.clone()))?;

            let alpha_mask = match repr {
                Repr::Sampled(sampled) => sampled.alpha_channel.as_ref().map(|mask_data| {
                    let soft_mask_id = soft_mask_id.unwrap();
                    let mask_stream = mask_data.stream(&serialize_settings, writer_settings);
                    let mut s_mask = chunk.image_xobject(soft_mask_id, mask_stream.encoded_data());
                    mask_stream.write_filters(s_mask.deref_mut().deref_mut());
                    s_mask.width(self.size().0 as i32);
                    s_mask.height(self.size().1 as i32);
                    s_mask.pair(
                        Name(b"ColorSpace"),
                        // Mask color space must be device gray -- see Table 145.
                        DEVICE_GRAY.to_pdf_name(),
                    );

                    if self.0.interpolate {
                        s_mask.interpolate(true);
                    }

                    s_mask.bits_per_component(repr.bits_per_component().as_u8() as i32);
                    soft_mask_id
                }),
                Repr::Jpeg(_) => None,
            };

            let filter_stream = match repr {
                Repr::Sampled(s) => s.color_channel.stream(&serialize_settings, writer_settings),
                Repr::Jpeg(j) => FilterStreamBuilder::new_from_jpeg_data(j.data.as_ref())
                    .finish(&serialize_settings),
            };

            let mut image_x_object = chunk.image_xobject(root_ref, filter_stream.encoded_data());
            filter_stream.write_filters(image_x_object.deref_mut().deref_mut());
            image_x_object.width(self.size().0 as i32);
            image_x_object.height(self.size().1 as i32);

            if let Some(icc_ref) = icc_ref {
                image_x_object.pair(Name(b"ColorSpace"), icc_ref);
            } else {
                set_colorspace(cs, image_x_object.deref_mut());
            }

            if self.0.interpolate {
                image_x_object.interpolate(true);
            }

            // Photoshop CMYK images need to be inverted, see
            // https://github.com/sile-typesetter/libtexpdf/blob/1891bee5e0b73165e4a259f910d3ea3fe1df0b42/jpegimage.c#L25-L51
            // I'm not sure if this applies to all JPEG CMYK images out there, but for now we just
            // always do it. In libtexpdf, they only seem to do it if they can find the Adobe APP
            // marker.
            if let Repr::Jpeg(j) = repr {
                if j.invert_cmyk {
                    image_x_object.decode([1.0, 0.0].repeat(self.0.metadata.num_components()));
                }
            }

            image_x_object.bits_per_component(repr.bits_per_component().as_u8() as i32);
            if let Some(soft_mask_id) = alpha_mask {
                image_x_object.s_mask(soft_mask_id);
            }
            image_x_object.finish();

            Ok(chunk)
        });

        chunk_container.streams.images.push(chunk);
    }
}

const PNG_TRANSFORMATIONS: Transformations = Transformations::EXPAND;

fn png_metadata(data: &[u8]) -> Result<ImageMetadata, String> {
    let cursor = Cursor::new(data);
    let mut decoder = png::Decoder::new(cursor);
    decoder.set_transformations(PNG_TRANSFORMATIONS);
    let reader = decoder
        .read_info()
        .map_err(|e| e.to_string().to_ascii_lowercase())?;
    // Craft patch: refused here too, so `Image::from_png` fails instead of the deferred decode.
    if reader
        .output_buffer_size()
        .is_none_or(|n| n > MAX_DECODED_PNG_BYTES)
    {
        return Err("image is too large".to_string());
    }
    let info = reader.info();

    let size = (info.width, info.height);
    let (color_type, bit_depth) = reader.output_color_type();
    let bits_per_component = match bit_depth {
        // We will normalize to 8 when decoding.
        BitDepth::One | BitDepth::Two | BitDepth::Four | BitDepth::Eight => BitsPerComponent::Eight,
        BitDepth::Sixteen => BitsPerComponent::Sixteen,
    };

    let (image_color_space, has_alpha) = match color_type {
        ColorType::Grayscale => (ImageColorspace::Luma, false),
        ColorType::GrayscaleAlpha => (ImageColorspace::Luma, true),
        ColorType::Rgb => (ImageColorspace::Rgb, false),
        ColorType::Rgba => (ImageColorspace::Rgb, true),
        ColorType::Indexed => {
            return Err("image uses an indexed color space, which is unsupported".to_string())
        }
    };
    let icc = info
        .icc_profile
        .as_ref()
        .and_then(|i| get_icc_profile_type(i, image_color_space));

    Ok(ImageMetadata {
        has_alpha,
        size,
        bits_per_component,
        color_space: image_color_space,
        icc,
        device_n: None,
    })
}

/// Craft patch: most bytes a PNG may decode to (16384 x 16384 RGBA8). The header alone sets the
/// output size, so it is checked before any pixel data, and reserved fallibly, so that a bad
/// image is an error instead of an allocation failure that ends the process.
const MAX_DECODED_PNG_BYTES: usize = 1 << 30;

fn decode_png(data: &[u8]) -> Result<Repr, String> {
    let cursor = Cursor::new(data);
    let mut decoder = png::Decoder::new(cursor);
    decoder.set_transformations(PNG_TRANSFORMATIONS);
    let mut reader = decoder
        .read_info()
        .map_err(|e| e.to_string().to_ascii_lowercase())?;
    let size = reader
        .output_buffer_size()
        .filter(|&n| n <= MAX_DECODED_PNG_BYTES)
        .ok_or("image is too large")?;
    let mut img_data = Vec::new();
    img_data
        .try_reserve_exact(size)
        .map_err(|_| "image is too large".to_string())?;
    img_data.resize(size, 0);
    let _ = reader
        .next_frame(&mut img_data)
        .map_err(|e| e.to_string())?;
    let (color_type, bit_depth) = reader.output_color_type();

    let color_space = match color_type {
        ColorType::Rgb => ColorSpace::RGB,
        ColorType::Rgba => ColorSpace::RGBA,
        ColorType::Grayscale => ColorSpace::Luma,
        ColorType::GrayscaleAlpha => ColorSpace::LumaA,
        _ => unreachable!(),
    };

    let (color_channel, alpha_channel, bits_per_component) = match bit_depth {
        BitDepth::Eight => handle_u8_image(&img_data, color_space, reader.info().width)?,
        BitDepth::Sixteen => handle_u16_image(&img_data, color_space, reader.info().width)?,
        _ => return Err("image has an unsupported bit-depth".to_string()),
    };

    Ok(Repr::Sampled(SampledRepr {
        color_channel,
        alpha_channel,
        bits_per_component,
    }))
}

fn jpeg_metadata(data: &[u8]) -> Result<ImageMetadata, String> {
    let reader = Cursor::new(data);
    let mut decoder = JpegDecoder::new(reader);
    decoder
        .decode_headers()
        .map_err(|e| e.to_string().to_ascii_lowercase())?;

    let size = {
        let dimensions = decoder
            .dimensions()
            .ok_or("failed to read image dimensions".to_string())?;
        (dimensions.0 as u32, dimensions.1 as u32)
    };

    let image_color_space = decoder
        .input_colorspace()
        .and_then(|c| c.try_into().ok())
        .ok_or("failed to read image colorspace".to_string())?;

    let icc = decoder
        .icc_profile()
        .and_then(|d| get_icc_profile_type(&d, image_color_space));

    Ok(ImageMetadata {
        has_alpha: false,
        size,
        bits_per_component: BitsPerComponent::Eight,
        color_space: image_color_space,
        icc,
        device_n: None,
    })
}

fn decode_jpeg(data: Data) -> Result<Repr, String> {
    let reader = Cursor::new(data.as_ref());
    let mut decoder = JpegDecoder::new(reader);
    decoder
        .decode_headers()
        .map_err(|e| e.to_string().to_ascii_lowercase())?;

    let input_color_space = decoder
        .input_colorspace()
        .ok_or("failed to read image colorspace".to_string())?;

    if matches!(
        input_color_space,
        ColorSpace::Luma
            | ColorSpace::YCbCr
            | ColorSpace::RGB
            | ColorSpace::CMYK
            | ColorSpace::YCCK
    ) {
        Ok(Repr::Jpeg(JpegRepr {
            data,
            bits_per_component: BitsPerComponent::Eight,
            invert_cmyk: matches!(input_color_space, ColorSpace::YCCK | ColorSpace::CMYK),
        }))
    } else {
        // JPEGs shouldn't be able to have a different color space?
        Err("image has an unknown color space".to_string())
    }
}

fn decode_gif(data: Data) -> Result<Repr, String> {
    let mut decoder = gif::DecodeOptions::new();
    decoder.set_color_output(gif::ColorOutput::RGBA);
    let mut decoder = decoder
        .read_info(data.as_ref())
        .map_err(|e| e.to_string().to_ascii_lowercase())?;
    let width = u32::from(decoder.width());
    let first_frame = decoder
        .read_next_frame()
        .map_err(|e| e.to_string())?
        .ok_or("GIF image seems to be empty".to_string())?;

    let (color_channel, alpha_channel, bits_per_component) =
        handle_u8_image(first_frame.buffer.as_ref(), ColorSpace::RGBA, width)?;

    Ok(Repr::Sampled(SampledRepr {
        color_channel,
        alpha_channel,
        bits_per_component,
    }))
}

fn gif_metadata(data: &[u8]) -> Result<ImageMetadata, String> {
    let size = imagesize::blob_size(data).map_err(|e| e.to_string().to_ascii_lowercase())?;

    Ok(ImageMetadata {
        // We always decode GIFs using RGBA, see `decode_gif`
        has_alpha: true,
        bits_per_component: BitsPerComponent::Eight,
        size: (size.width as u32, size.height as u32),
        color_space: ImageColorspace::Rgb,
        icc: None,
        device_n: None,
    })
}

fn webp_metadata(data: &[u8]) -> Result<ImageMetadata, String> {
    let mut decoder = image_webp::WebPDecoder::new(std::io::Cursor::new(data))
        .map_err(|e| e.to_string().to_ascii_lowercase())?;
    let size = decoder.dimensions();
    let color_space = ImageColorspace::Rgb;
    let icc = decoder
        .icc_profile()
        .map_err(|e| e.to_string().to_ascii_lowercase())?
        .and_then(|d| get_icc_profile_type(&d, color_space));

    Ok(ImageMetadata {
        has_alpha: decoder.has_alpha(),
        bits_per_component: BitsPerComponent::Eight,
        size,
        color_space,
        icc,
        device_n: None,
    })
}

fn decode_webp(data: Data) -> Result<Repr, String> {
    let mut decoder = image_webp::WebPDecoder::new(std::io::Cursor::new(data.as_ref()))
        .map_err(|e| e.to_string().to_ascii_lowercase())?;
    let mut first_frame = vec![0; decoder.output_buffer_size().ok_or("image is too large")?];
    decoder
        .read_image(&mut first_frame)
        .map_err(|e| e.to_string().to_ascii_lowercase())?;

    let color_space = if decoder.has_alpha() {
        ColorSpace::RGBA
    } else {
        ColorSpace::RGB
    };

    let (color_channel, alpha_channel, bits_per_component) =
        handle_u8_image(&first_frame, color_space, decoder.dimensions().0)?;

    Ok(Repr::Sampled(SampledRepr {
        color_channel,
        alpha_channel,
        bits_per_component,
    }))
}

/// Craft patch: an empty vector with room for `capacity` bytes, or an error instead of the
/// allocation failure that would end the process. Splitting a decoded image into colour and alpha
/// briefly needs about twice its size beside the decoded pixels.
fn try_buffer(capacity: usize) -> Result<Vec<u8>, String> {
    let mut v = Vec::new();
    v.try_reserve_exact(capacity)
        .map_err(|_| "image is too large".to_string())?;
    Ok(v)
}

type SplitImage = (SampledPlane, Option<SampledPlane>, BitsPerComponent);

fn handle_u8_image(data: &[u8], cs: ColorSpace, width: u32) -> Result<SplitImage, String> {
    let mut alphas = if cs.has_alpha() {
        try_buffer(data.len() / cs.num_components())?
    } else {
        Vec::new()
    };

    let color_channel = match cs {
        ColorSpace::RGB => SampledPlane::new(data, width, 3, BitsPerComponent::Eight),
        ColorSpace::RGBA => {
            let mut buf = try_buffer(data.len() * 3 / 4)?;
            data.chunks_exact(4).for_each(|data| {
                buf.extend_from_slice(&data[0..3]);
                alphas.push(data[3]);
            });
            SampledPlane::new(&buf, width, 3, BitsPerComponent::Eight)
        }
        ColorSpace::Luma => SampledPlane::new(data, width, 1, BitsPerComponent::Eight),
        ColorSpace::LumaA => {
            let mut buf = try_buffer(data.len() / 2)?;
            data.chunks_exact(2).for_each(|data| {
                buf.push(data[0]);
                alphas.push(data[1]);
            });
            SampledPlane::new(&buf, width, 1, BitsPerComponent::Eight)
        }
        // PNG/WEBP/GIF only support those three, so should be enough?
        _ => unimplemented!(),
    };

    let alpha_channel = if !alphas.is_empty() && alphas.iter().any(|v| *v != 255) {
        Some(SampledPlane::new(
            &alphas,
            width,
            1,
            BitsPerComponent::Eight,
        ))
    } else {
        None
    };

    Ok((color_channel, alpha_channel, BitsPerComponent::Eight))
}

fn handle_u16_image(data: &[u8], cs: ColorSpace, width: u32) -> Result<SplitImage, String> {
    let mut alphas = if cs.has_alpha() {
        try_buffer(data.len() / cs.num_components())?
    } else {
        Vec::new()
    };

    let encoded_image = match cs {
        ColorSpace::RGB => SampledPlane::new(data, width, 3, BitsPerComponent::Sixteen),
        ColorSpace::RGBA => {
            let mut buf = try_buffer(data.len() * 3 / 4)?;
            data.chunks_exact(8).for_each(|data| {
                buf.extend_from_slice(&data[0..6]);
                alphas.extend_from_slice(&data[6..]);
            });
            SampledPlane::new(&buf, width, 3, BitsPerComponent::Sixteen)
        }
        ColorSpace::Luma => SampledPlane::new(data, width, 1, BitsPerComponent::Sixteen),
        ColorSpace::LumaA => {
            let mut buf = try_buffer(data.len() / 2)?;
            data.chunks_exact(4).for_each(|data| {
                buf.extend_from_slice(&data[0..2]);
                alphas.extend_from_slice(&data[2..]);
            });
            SampledPlane::new(&buf, width, 1, BitsPerComponent::Sixteen)
        }
        // PNG/WEBP/GIF only support those three, so should be enough?
        _ => unimplemented!(),
    };

    let encoded_mask = if !alphas.is_empty() {
        Some(SampledPlane::new(
            &alphas,
            width,
            1,
            BitsPerComponent::Sixteen,
        ))
    } else {
        None
    };

    Ok((encoded_image, encoded_mask, BitsPerComponent::Sixteen))
}

fn get_icc_profile_type(data: &[u8], color_space: ImageColorspace) -> Option<GenericICCProfile> {
    let wrapper = match color_space {
        ImageColorspace::Rgb => GenericICCProfile::Rgb(ICCProfile::new(data)?),
        ImageColorspace::Luma => GenericICCProfile::Luma(ICCProfile::new(data)?),
        ImageColorspace::Cmyk => GenericICCProfile::Cmyk(ICCProfile::new(data)?),
        ImageColorspace::DeviceN => return None,
    };

    Some(wrapper)
}

#[cfg(test)]
mod tests {
    use crate::image::Image;
    use std::sync::Arc;

    #[test]
    fn invalid_png_image() {
        let e = Image::from_png(Arc::new(b"dfngiudfg".to_vec()).into(), false);
        assert!(e.is_err());
    }

    /// A PNG whose header alone claims `width` x `height` RGBA16, with an empty IDAT.
    fn png_header(width: u32, height: u32) -> Vec<u8> {
        fn crc(bytes: &[u8]) -> u32 {
            let mut c = !0u32;
            for &b in bytes {
                c ^= u32::from(b);
                for _ in 0..8 {
                    c = if c & 1 != 0 { 0xEDB8_8320 ^ (c >> 1) } else { c >> 1 };
                }
            }
            !c
        }
        fn chunk(out: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]) {
            out.extend_from_slice(&(data.len() as u32).to_be_bytes());
            let start = out.len();
            out.extend_from_slice(kind);
            out.extend_from_slice(data);
            let sum = crc(&out[start..]);
            out.extend_from_slice(&sum.to_be_bytes());
        }
        let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
        let mut ihdr = Vec::new();
        ihdr.extend_from_slice(&width.to_be_bytes());
        ihdr.extend_from_slice(&height.to_be_bytes());
        ihdr.extend_from_slice(&[16, 6, 0, 0, 0]);
        chunk(&mut out, b"IHDR", &ihdr);
        chunk(&mut out, b"IDAT", &[0x78, 0x9C, 0x03, 0x00, 0x00, 0x00, 0x00, 0x01]);
        chunk(&mut out, b"IEND", &[]);
        out
    }

    #[test]
    fn a_png_header_claiming_a_huge_image_is_refused_before_allocating() {
        // 65535 x 65535 RGBA16 would be 34 GB of output.
        let huge = png_header(65_535, 65_535);
        assert!(Image::from_png(Arc::new(huge.clone()).into(), false).is_err());
        assert!(super::decode_png(&huge).is_err());
    }

    #[test]
    fn rgba_split_buffers_are_reserved_fallibly() {
        assert!(super::try_buffer(usize::MAX).is_err());
        let (color, alpha, _) =
            super::handle_u8_image(&[1, 2, 3, 128, 4, 5, 6, 255], super::ColorSpace::RGBA, 2)
                .unwrap();
        assert!(!color.raw.is_empty() && alpha.is_some());
        let (_, alpha, _) = super::handle_u16_image(&[0; 16], super::ColorSpace::RGBA, 2).unwrap();
        assert!(alpha.is_some());
    }

    /// A 1-bit image: rows padded to a whole byte, no alpha channel.
    #[test]
    fn one_bit_images_take_byte_padded_rows_and_no_alpha() {
        use super::{BitsPerComponent, CustomImage, ImageColorspace};
        #[derive(Clone, Hash)]
        struct Bits(Vec<u8>, (u32, u32), bool);
        impl CustomImage for Bits {
            fn color_channel(&self) -> &[u8] {
                &self.0
            }
            fn alpha_channel(&self) -> Option<&[u8]> {
                self.2.then_some(self.0.as_slice())
            }
            fn bits_per_component(&self) -> BitsPerComponent {
                BitsPerComponent::One
            }
            fn size(&self) -> (u32, u32) {
                self.1
            }
            fn icc_profile(&self) -> Option<&[u8]> {
                None
            }
            fn color_space(&self) -> ImageColorspace {
                ImageColorspace::Luma
            }
        }
        // 13 pixels wide: two bytes a row.
        assert!(Image::from_custom(Bits(vec![0; 6], (13, 3), false), false).is_ok());
        assert!(Image::from_custom(Bits(vec![0; 5], (13, 3), false), false).is_err());
        assert!(Image::from_custom(Bits(vec![0; 6], (13, 3), true), false).is_err());
    }

    /// 1-bit rows take PNG Up prediction as whole bytes (patch 19's encoder).
    #[test]
    fn one_bit_rows_are_predicted_as_whole_bytes() {
        use std::io::Read;
        // 13 pixels wide: two bytes a row; four rows.
        let data = [0b1010_1010, 0b1000_0000, 0b1010_1010, 0b1000_0000, 0xFF, 0xF8, 0, 0];
        let encoded = super::png_up_encode(&data, 13, 1, super::BitsPerComponent::One, usize::MAX)
            .expect("1-bit rows are predicted");
        let mut tagged = Vec::new();
        flate2::read::ZlibDecoder::new(encoded.as_slice())
            .read_to_end(&mut tagged)
            .unwrap();
        assert_eq!(tagged.len(), 4 * 3, "a tag byte and two sample bytes a row");
        let mut previous = [0u8; 2];
        let mut decoded = Vec::new();
        for row in tagged.chunks_exact(3) {
            assert_eq!(row[0], 2, "PNG Up");
            for i in 0..2 {
                previous[i] = row[i + 1].wrapping_add(previous[i]);
            }
            decoded.extend_from_slice(&previous);
        }
        assert_eq!(decoded, data);
    }

    #[test]
    fn invalid_jpeg_image() {
        let e = Image::from_jpeg(Arc::new(b"dfngiudfg".to_vec()).into(), false);
        assert!(e.is_err());
    }
}
