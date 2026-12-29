use crate::CacheKey;
use crate::color::Color;
use crate::pattern::Pattern;
use crate::util::hash128;
use crate::x_object::ImageXObject;
use hayro_syntax::object::Stream;
use kurbo::{BezPath, Cap, Join};
use smallvec::{SmallVec, smallvec};

/// A clip path.
#[derive(Debug, Clone)]
pub struct ClipPath {
    /// The clipping path.
    pub path: BezPath,
    /// The fill rule.
    pub fill: FillRule,
}

impl CacheKey for ClipPath {
    fn cache_key(&self) -> u128 {
        hash128(&(&self.path.to_svg(), &self.fill))
    }
}

/// A stencil image.
pub struct StencilImage<'a, 'b> {
    pub(crate) paint: Paint<'a>,
    pub(crate) image_xobject: ImageXObject<'b>,
}

impl<'a, 'b> StencilImage<'a, 'b> {
    /// Perform some operation with the stencil data of the image.
    ///
    /// The second argument allows you to give the image decoder a hint for
    /// what resolution of the image you want to have. Note that this does not
    /// mean that the resulting image will have that dimension. Instead, it allows
    /// the image decoder to extract a lower-resolution version of the image in
    /// certain cases.
    pub fn with_stencil(
        &self,
        func: impl FnOnce(LumaData, &Paint<'a>),
        target_dimension: Option<(u32, u32)>,
    ) {
        if let Some(decoded) = self.image_xobject.decoded_mask(target_dimension) {
            func(decoded.luma, &self.paint);
        }
    }

    // These are hidden since clients are supposed to call get the
    // width/height from `LumaData` instead.
    #[doc(hidden)]
    pub fn width(&self) -> u32 {
        self.image_xobject.width()
    }

    #[doc(hidden)]
    pub fn height(&self) -> u32 {
        self.image_xobject.height()
    }
}

impl CacheKey for StencilImage<'_, '_> {
    fn cache_key(&self) -> u128 {
        self.image_xobject.cache_key()
    }
}

/// A raster image.
///
/// Craft patch (alpha is shape): the second field is the `AIS` of this draw (see
/// [`RasterImage::alpha_is_shape`]).
pub struct RasterImage<'a>(pub(crate) ImageXObject<'a>, pub(crate) bool);

impl RasterImage<'_> {
    /// Perform some operation with the RGB and alpha channel of the image.
    ///
    /// The second argument allows you to give the image decoder a hint for
    /// what resolution of the image you want to have. Note that this does not
    /// mean that the resulting image will have that dimension. Instead, it allows
    /// the image decoder to extract a lower-resolution version of the image in
    /// certain cases.
    pub fn with_rgba(
        &self,
        func: impl FnOnce(ImageData, Option<LumaData>),
        target_dimension: Option<(u32, u32)>,
    ) {
        self.with_rgba_and_shape(|image, alpha, _| func(image, alpha), target_dimension);
    }

    /// Craft patch (knockout groups): [`with_rgba`](Self::with_rgba), and whether the alpha channel is
    /// part of the shape of the image: that of an explicit mask or a color key always is, and that of a
    /// soft mask only with [`alpha_is_shape`](Self::alpha_is_shape) (ISO 32000-2 §11.6.5.3). `true` for
    /// an image without a mask, whose alpha is 1. Only the decode tells: `/SMaskInData` can select an
    /// opacity that the data doesn't have, and then the image's other masks apply.
    pub fn with_rgba_and_shape(
        &self,
        func: impl FnOnce(ImageData, Option<LumaData>, bool),
        target_dimension: Option<(u32, u32)>,
    ) {
        if let Some(decoded) = self.0.decoded_raster(target_dimension) {
            func(decoded.image, decoded.alpha, self.1 || !decoded.soft_mask);
        }
    }

    /// Return the underlying stream object.
    ///
    /// This allows you to get access to the raw encoded image data, without doing any decoding.
    pub fn stream(&self) -> &Stream<'_> {
        self.0.stream()
    }

    // These are hidden since clients are supposed to call get the
    // width/height from `LumaData` instead.
    #[doc(hidden)]
    pub fn width(&self) -> u32 {
        self.0.width()
    }

    #[doc(hidden)]
    pub fn height(&self) -> u32 {
        self.0.height()
    }
}

impl RasterImage<'_> {
    /// Craft patch (flatten): the image's samples as inks, in its own color space (see
    /// [`InkImage`]); process colour converts through `simulation` where plate mode converts it.
    pub fn with_inks(
        &self,
        simulation: Option<&crate::color::CmykSimulation>,
        func: impl FnOnce(InkImage),
    ) {
        if let Some(image) = crate::x_object::decode_inks(&self.0, simulation) {
            func(image);
        }
    }

    /// Craft patch (default spaces): the default color space (`/DefaultGray`, `/DefaultRGB` or
    /// `/DefaultCMYK` of the resources in scope, ISO 32000-2 §8.6.5.6) that this draw of the
    /// image uses in place of its device space, with the cache key of the object it was read
    /// from. `None` when the image is drawn in its own color space, an Indexed, Separation or
    /// DeviceN one whose base or alternate a default replaces included. The same image drawn
    /// where a default is in scope and where none is answers each draw by its own scope.
    pub fn default_color_space(&self) -> Option<(&crate::color::ColorSpace, u128)> {
        self.0.default_color_space()
    }

    /// Craft patch (alpha is shape): the alpha source parameter (`AIS`, ISO 32000-2 §11.6.4.3) of
    /// the graphics state that this draw of the image has. When it is `true`, the image's soft
    /// mask (`/SMask`, or the alpha that `/SMaskInData` selects) is a shape, and an opacity
    /// otherwise. The parameter does not change what an explicit mask or a color key means, which
    /// always bound the shape.
    pub fn alpha_is_shape(&self) -> bool {
        self.1
    }

    /// Craft patch (image masks and the soft mask): whether the alpha of the image comes from a
    /// color key `/Mask`, which bounds the shape of the image.
    pub fn is_color_keyed(&self) -> bool {
        self.0.has_colour_key_mask()
    }
}

/// Craft patch (flatten): a raster image decoded into inks rather than RGB.
#[derive(Clone)]
pub struct InkImage {
    /// The width in samples.
    pub width: u32,
    /// The height in samples.
    pub height: u32,
    /// What each sample's values are.
    pub space: crate::color::InkSpace,
    /// The image's color space (an Indexed space itself, not its base).
    pub color_space: crate::color::ColorSpace,
    /// `space.len()` bytes per sample, rows top to bottom, 255 = 1.0.
    pub samples: Vec<u8>,
    /// The `/SMask`, `/Mask` or `/SMaskInData` alpha, at its own size.
    pub alpha: Option<LumaData>,
    /// As [`RgbData::scale_factors`].
    pub scale_factors: (f32, f32),
}

impl CacheKey for RasterImage<'_> {
    fn cache_key(&self) -> u128 {
        self.0.cache_key()
    }
}

/// A type of image.
pub enum Image<'a, 'b> {
    /// A stencil image.
    Stencil(StencilImage<'a, 'b>),
    /// A normal raster image.
    Raster(RasterImage<'b>),
}

impl Image<'_, '_> {
    // These are hidden since clients are supposed to call get the
    // width/height from `LumaData/RgbData` instead.
    #[doc(hidden)]
    pub fn width(&self) -> u32 {
        match self {
            Image::Stencil(s) => s.width(),
            Image::Raster(r) => r.width(),
        }
    }

    // These are hidden since clients are supposed to call get the
    // width/height from `LumaData/RgbData` instead.
    #[doc(hidden)]
    pub fn height(&self) -> u32 {
        match self {
            Image::Stencil(s) => s.height(),
            Image::Raster(r) => r.height(),
        }
    }
}

impl CacheKey for Image<'_, '_> {
    fn cache_key(&self) -> u128 {
        match self {
            Image::Stencil(i) => i.cache_key(),
            Image::Raster(i) => i.cache_key(),
        }
    }
}

/// A structure holding 3-channel RGB data.
#[derive(Clone)]
pub struct RgbData {
    /// The actual data. It is guaranteed to have the length width * height * 3.
    pub data: Vec<u8>,
    /// The width.
    pub width: u32,
    /// The height.
    pub height: u32,
    /// Whether the image should be interpolated.
    pub interpolate: bool,
    /// PdfCraft patch (#1700): whether the source is 1 bit per component (a `/BitsPerComponent 1`
    /// image, or a stencil mask). Minified, such a source is area-averaged instead of sampled:
    /// picking samples drops one-pixel strokes (image-mask glyphs, fax-era and OCR fonts). See
    /// `Renderer::draw_image`.
    pub one_bit: bool,
    /// Additional scaling factors to apply to the image.
    ///
    /// In most cases, those factors will just be 1.0, and you can
    /// ignore them. There are two situations in which they will not be equal
    /// to 1:
    /// 1) The PDF provided wrong metadata about the width/height of the image,
    ///    which needs to be corrected
    /// 2) A lower resolution of the image was requested, in which case it needs
    ///    to be scaled up so that it still covers the same area.
    ///
    /// The first number indicates the x scaling factor, the second number the
    /// y scaling factor.
    pub scale_factors: (f32, f32),
}

/// A structure holding 1-channel luma data.
#[derive(Clone)]
pub struct LumaData {
    /// The actual data. It is guaranteed to have the length width * height.
    pub data: Vec<u8>,
    /// The width.
    pub width: u32,
    /// The height.
    pub height: u32,
    /// Whether the image should be interpolated.
    pub interpolate: bool,
    /// PdfCraft patch (#1700): whether the source is 1 bit per component, as for [`RgbData`].
    pub one_bit: bool,
    /// Additional scaling factors to apply to the image.
    ///
    /// In most cases, those factors will just be 1.0, and you can
    /// ignore them. There are two situations in which they will not be equal
    /// to 1:
    /// 1) The PDF provided wrong metadata about the width/height of the image,
    ///    which needs to be corrected
    /// 2) A lower resolution of the image was requested, in which case it needs
    ///    to be scaled up so that it still covers the same area.
    ///
    /// The first number indicates the x scaling factor, the second number the
    /// y scaling factor.
    pub scale_factors: (f32, f32),
}

/// The color data of a raster image, either 3-channel RGB or 1-channel luma.
#[derive(Clone)]
pub enum ImageData {
    /// 3-channel RGB data.
    Rgb(RgbData),
    /// 1-channel grayscale data.
    Luma(LumaData),
}

impl ImageData {
    /// The width of the image.
    pub fn width(&self) -> u32 {
        match self {
            Self::Rgb(d) => d.width,
            Self::Luma(d) => d.width,
        }
    }

    /// The height of the image.
    pub fn height(&self) -> u32 {
        match self {
            Self::Rgb(d) => d.height,
            Self::Luma(d) => d.height,
        }
    }

    /// Whether the image should be interpolated.
    pub fn interpolate(&self) -> bool {
        match self {
            Self::Rgb(d) => d.interpolate,
            Self::Luma(d) => d.interpolate,
        }
    }

    /// PdfCraft patch (#1700): whether the source is 1 bit per component, so a minified draw
    /// averages its pixels instead of picking them.
    pub fn one_bit(&self) -> bool {
        match self {
            Self::Rgb(d) => d.one_bit,
            Self::Luma(d) => d.one_bit,
        }
    }

    /// The scaling factors of the image.
    pub fn scale_factors(&self) -> (f32, f32) {
        match self {
            Self::Rgb(d) => d.scale_factors,
            Self::Luma(d) => d.scale_factors,
        }
    }
}

/// A type of paint.
#[derive(Clone, Debug)]
pub enum Paint<'a> {
    /// A solid RGBA color.
    Color(Color),
    /// A PDF pattern.
    Pattern(Box<Pattern<'a>>),
}

impl CacheKey for Paint<'_> {
    fn cache_key(&self) -> u128 {
        match self {
            Paint::Color(c) => {
                // TODO: We should actually cache the color with color space etc., not just the
                // RGBA8 version.
                hash128(&c.to_rgba().to_rgba8())
            }
            Paint::Pattern(p) => p.cache_key(),
        }
    }
}

/// The draw mode that should be used for a path.
#[derive(Clone, Debug)]
pub enum PathDrawMode {
    /// Draw using a fill.
    Fill(FillRule),
    /// Draw using a stroke.
    Stroke(StrokeProps),
}

/// The draw mode that should be used for a glyph.
#[derive(Clone, Debug)]
pub enum GlyphDrawMode {
    /// Draw using a fill.
    Fill,
    /// Draw using a stroke.
    Stroke(StrokeProps),
    /// PdfCraft patch: text that shapes a clip; report it without painting a glyph.
    Clip,
    /// Invisible text (for text extraction but not visual rendering).
    Invisible,
}

/// Stroke properties.
#[derive(Clone, Debug)]
pub struct StrokeProps {
    /// The line width.
    pub line_width: f32,
    /// The line cap.
    pub line_cap: Cap,
    /// The line join.
    pub line_join: Join,
    /// The miter limit.
    pub miter_limit: f32,
    /// The dash array.
    pub dash_array: SmallVec<[f32; 4]>,
    /// The dash offset.
    pub dash_offset: f32,
}

impl Default for StrokeProps {
    fn default() -> Self {
        Self {
            line_width: 1.0,
            line_cap: Cap::Butt,
            line_join: Join::Miter,
            miter_limit: 10.0,
            dash_array: smallvec![],
            dash_offset: 0.0,
        }
    }
}

/// A fill rule.
#[derive(Clone, Debug, Copy, Hash, PartialEq, Eq)]
pub enum FillRule {
    /// Non-zero filling.
    NonZero,
    /// Even-odd filling.
    EvenOdd,
}

/// A blend mode.
#[derive(Clone, Debug, Copy, Hash, PartialEq, Eq, Default)]
pub enum BlendMode {
    /// Normal blend mode (default).
    #[default]
    Normal,
    /// Multiply blend mode.
    Multiply,
    /// Screen blend mode.
    Screen,
    /// Overlay blend mode.
    Overlay,
    /// Darken blend mode.
    Darken,
    /// Lighten blend mode.
    Lighten,
    /// `ColorDodge` blend mode.
    ColorDodge,
    /// `ColorBurn` blend mode.
    ColorBurn,
    /// `HardLight` blend mode.
    HardLight,
    /// `SoftLight` blend mode.
    SoftLight,
    /// Difference blend mode.
    Difference,
    /// Exclusion blend mode.
    Exclusion,
    /// Hue blend mode.
    Hue,
    /// Saturation blend mode.
    Saturation,
    /// Color blend mode.
    Color,
    /// Luminosity blend mode.
    Luminosity,
}
