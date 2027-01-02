//! `/Interpolate` of written images and of their soft masks, and which images are written once.
#![cfg(feature = "write")]
#![allow(clippy::unwrap_used, clippy::panic)]

use std::hash::{Hash, Hasher};
use std::sync::Arc;

use backend::SerializeSettings;
use backend::color::rgb;
use backend::color::separation::{SeparationColorant, SeparationSpace};
use backend::configure::{Archival, PdfVersion, ValidationError};
use backend::geom::Size;
use backend::image::{BitsPerComponent, CustomImage, Image, ImageColorspace};
use backend::page::PageSettings;
use craft_pdf::write::{self, Metadata, WriteError, Writer, backend};
use hayro_syntax::object::{Array, Object, Stream};

/// Two pixels, with a soft mask when `alpha` is set.
#[derive(Clone)]
struct Pixels {
    color: Vec<u8>,
    space: ImageColorspace,
    alpha: Option<[u8; 2]>,
    interpolate_alpha: Option<bool>,
}

impl Pixels {
    fn cmyk(interpolate_alpha: Option<bool>) -> Self {
        Self { color: vec![0, 102, 255, 0, 255, 0, 0, 51], space: ImageColorspace::Cmyk, alpha: Some([255, 64]), interpolate_alpha }
    }

    /// In the tints of the spot Gold.
    fn spot(interpolate_alpha: Option<bool>) -> Self {
        Self { color: vec![255, 128], space: ImageColorspace::DeviceN, alpha: Some([255, 64]), interpolate_alpha }
    }
}

/// Leaves out `interpolate_alpha`, so only the writer can tell two settings apart.
impl Hash for Pixels {
    fn hash<H: Hasher>(&self, state: &mut H) {
        (&self.color, self.space, self.alpha).hash(state);
    }
}

impl CustomImage for Pixels {
    fn color_channel(&self) -> &[u8] {
        &self.color
    }
    fn alpha_channel(&self) -> Option<&[u8]> {
        self.alpha.as_ref().map(<[u8; 2]>::as_slice)
    }
    fn bits_per_component(&self) -> BitsPerComponent {
        BitsPerComponent::Eight
    }
    fn size(&self) -> (u32, u32) {
        (2, 1)
    }
    fn icc_profile(&self) -> Option<&[u8]> {
        None
    }
    fn color_space(&self) -> ImageColorspace {
        self.space
    }
    fn separation_space(&self) -> Option<SeparationSpace> {
        Some(SeparationSpace::new(SeparationColorant::Custom("Gold".into()), rgb::Color::new(212, 175, 55).into()))
    }
    fn interpolate_alpha(&self) -> Option<bool> {
        self.interpolate_alpha
    }
}

/// `images` on one page, in a PDF/A-2b file when `archival` is set.
fn page_of(images: Vec<Image>, archival: bool) -> Result<Vec<u8>, WriteError> {
    let configuration = write::configuration(PdfVersion::Pdf17, archival.then_some(Archival::A2_B)).unwrap();
    let settings = SerializeSettings { configuration, ..Default::default() };
    let created = Some(backend::metadata::DateTime::new(2026).month(10).day(9));
    let mut writer = Writer::new(settings, Metadata { created, ..Default::default() });
    let mut page = writer.document_mut().start_page_with(PageSettings::from_wh(30.0, 10.0).unwrap());
    let mut surface = page.surface();
    for image in images {
        surface.draw_image(image, Size::from_wh(30.0, 10.0).unwrap());
    }
    surface.finish();
    page.finish();
    writer.finish()
}

/// What the file says about one image.
#[derive(Debug, PartialEq, Eq, PartialOrd, Ord)]
struct Written {
    size: (i32, i32),
    smooth: bool,
    /// The same of its soft mask, if it has one.
    smooth_mask: Option<bool>,
    /// The length of the profile that is its color space, if it has one.
    profile: Option<usize>,
}

/// The separate images that the page of `images` has, sorted.
fn written(images: Vec<Image>) -> Vec<Written> {
    let pdf = hayro_syntax::Pdf::new(Arc::new(page_of(images, false).unwrap())).unwrap();
    let page = pdf.pages().iter().next().unwrap();
    let objects = &page.resources().x_objects;
    let smooth = |image: &Stream<'_>| image.dict().get::<bool>(b"Interpolate".as_slice()).unwrap_or(false);
    let mut found: Vec<Written> = objects
        .keys()
        .map(|key| {
            let image = objects.get::<Stream<'_>>(key.as_ref()).unwrap();
            let dict = image.dict();
            Written {
                size: (dict.get(b"Width".as_slice()).unwrap(), dict.get(b"Height".as_slice()).unwrap()),
                smooth: smooth(&image),
                smooth_mask: dict.get::<Stream<'_>>(b"SMask".as_slice()).map(|mask| smooth(&mask)),
                profile: dict.get::<Array<'_>>(b"ColorSpace".as_slice()).and_then(|space| {
                    let mut parts = space.iter::<Object<'_>>();
                    let family = parts.next()?.into_name()?;
                    (family.as_str() == "ICCBased").then(|| parts.next().unwrap().into_stream().unwrap().decoded().unwrap().len())
                }),
            }
        })
        .collect();
    found.sort();
    found
}

/// The soft mask has the setting of the alpha channel, and the setting of the image without one.
#[cfg_attr(target_arch = "wasm32", wasm_bindgen_test::wasm_bindgen_test)]
#[cfg_attr(not(target_arch = "wasm32"), test)]
fn a_soft_mask_has_its_own_smoothing() {
    for (image, alpha, mask) in
        [(true, None, true), (false, None, false), (true, Some(false), false), (false, Some(true), true), (true, Some(true), true)]
    {
        for pixels in [Pixels::cmyk(alpha), Pixels::spot(alpha)] {
            let space = pixels.space;
            let found = written(vec![Image::from_custom(pixels, image).unwrap()]);
            let flags: Vec<_> = found.iter().map(|w| (w.smooth, w.smooth_mask)).collect();
            assert_eq!(flags, [(image, Some(mask))], "{space:?}, image {image}, alpha {alpha:?}");
        }
    }
}

/// Images that differ only in the smoothing of the soft mask are separate. Without an alpha channel
/// they are the same image.
#[cfg_attr(target_arch = "wasm32", wasm_bindgen_test::wasm_bindgen_test)]
#[cfg_attr(not(target_arch = "wasm32"), test)]
fn only_a_soft_mask_that_is_written_makes_another_image() {
    let masks = |alpha: Option<[u8; 2]>| -> Vec<_> {
        let images =
            [Some(true), Some(false), None, Some(true)].map(|setting| Image::from_custom(Pixels { alpha, ..Pixels::cmyk(setting) }, false).unwrap());
        written(images.into()).iter().map(|w| w.smooth_mask).collect()
    };
    assert_eq!(masks(Some([255, 64])), [Some(false), Some(true)]);
    assert_eq!(masks(None), [None]);
}

/// PDF/A allows no smoothing, in a soft mask either. The setting of an alpha channel that the image
/// does not have is not read.
#[cfg_attr(target_arch = "wasm32", wasm_bindgen_test::wasm_bindgen_test)]
#[cfg_attr(not(target_arch = "wasm32"), test)]
fn pdf_a_refuses_a_soft_mask_that_asks_for_smoothing() {
    let archived = |image: bool, pixels: Pixels| page_of(vec![Image::from_custom(pixels, image).unwrap()], true);
    archived(false, Pixels::spot(Some(false))).unwrap();
    archived(false, Pixels { alpha: None, ..Pixels::spot(Some(true)) }).unwrap();

    for (image, alpha) in [(false, true), (true, false)] {
        let Err(WriteError::Serialization(refused)) = archived(image, Pixels::spot(Some(alpha))) else {
            panic!("a PDF/A file has no smoothing: image {image}, alpha {alpha}");
        };
        let backend::error::KrillaError::Validation(errors) = *refused else { panic!("{refused:?}") };
        assert!(errors.iter().any(|(error, _)| matches!(error, ValidationError::ImageInterpolation(_))), "{errors:?}");
    }
}

/// The headers of a gray JPEG of one pixel, which are all that the writer reads.
fn gray_jpeg() -> Vec<u8> {
    let mut jpeg = vec![0xFF, 0xD8];
    // The frame: 8 bits, 1 x 1 pixels, one component.
    jpeg.extend([0xFF, 0xC0, 0, 11, 8, 0, 1, 0, 1, 1, 1, 0x11, 0]);
    // The scan of that component.
    jpeg.extend([0xFF, 0xDA, 0, 8, 1, 1, 0, 0, 63, 0]);
    jpeg.extend([0xFF, 0xD9]);
    jpeg
}

/// A GIF of one transparent pixel.
const GIF: &[u8] = b"GIF89a\x01\0\x01\0\x80\0\0\0\0\0\xFF\xFF\xFF\x21\xF9\x04\x01\0\0\0\0\x2C\0\0\0\0\x01\0\x01\0\0\x02\x02\x44\x01\0\x3B";

/// A lossless WebP of one transparent pixel.
const WEBP: &[u8] = b"RIFF\x1A\0\0\0WEBPVP8L\x0D\0\0\0\x2F\0\0\0\x10\x07\x10\x11\x11\x88\x88\xFE\x07\0";

/// The header of a gray version 2 profile, and zeros up to `len` bytes.
fn gray_profile(len: usize) -> Vec<u8> {
    let mut profile = vec![0; len];
    profile[8] = 2;
    profile[16..20].copy_from_slice(b"GRAY");
    profile
}

/// A file drawn twice with the same settings is written once. One drawn with other settings is
/// another image, which keeps its own.
#[cfg_attr(target_arch = "wasm32", wasm_bindgen_test::wasm_bindgen_test)]
#[cfg_attr(not(target_arch = "wasm32"), test)]
fn images_of_one_file_keep_their_own_settings() {
    type Read = fn(backend::Data, bool) -> Result<Image, String>;
    let png = craft_png::test_support::indexed_png(2, 2, &[10, 20, 30]).unwrap();
    let files: [(&str, Vec<u8>, Read, bool); 4] = [
        ("PNG", png, Image::from_png, true),
        ("JPEG", gray_jpeg(), Image::from_jpeg, false),
        ("GIF", GIF.to_vec(), Image::from_gif, true),
        ("WebP", WEBP.to_vec(), Image::from_webp, true),
    ];
    for (name, file, read, masked) in files {
        let images = [true, false, true].map(|smooth| read(file.clone().into(), smooth).unwrap());
        let found: Vec<_> = written(images.into()).iter().map(|w| (w.smooth, w.smooth_mask)).collect();
        assert_eq!(found, [false, true].map(|smooth| (smooth, masked.then_some(smooth))), "{name}");
    }

    let profiled = |len: Option<usize>| {
        let icc = len.map(|len| gray_profile(len).into());
        Image::from_jpeg_with_icc(gray_jpeg().into(), icc, false).unwrap()
    };
    let images = [None, Some(128), Some(132), None, Some(128)].map(profiled);
    let profiles: Vec<_> = written(images.into()).iter().map(|w| w.profile).collect();
    assert_eq!(profiles, [None, Some(128), Some(132)]);
}

/// The same bytes in rows of another length are another image.
#[cfg_attr(target_arch = "wasm32", wasm_bindgen_test::wasm_bindgen_test)]
#[cfg_attr(not(target_arch = "wasm32"), test)]
fn raw_pixels_of_another_size_are_another_image() {
    let image = |width, height| Image::from_rgba8([10, 20, 30, 255].repeat(8), width, height);
    let sizes: Vec<_> = written(vec![image(2, 4), image(4, 2), image(2, 4)]).iter().map(|w| w.size).collect();
    assert_eq!(sizes, [(2, 4), (4, 2)]);
}
