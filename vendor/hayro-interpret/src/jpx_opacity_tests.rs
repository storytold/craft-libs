//! JPX opacity patch (pdfcraft #7292) tests: a JPEG 2000 image with `/SMaskInData 2` has an
//! opacity channel the colours were premultiplied by (ISO 32000-2 Table 87, T.800 Table I.16). It
//! is the image's soft mask, and the colours are divided by it again. It used to be dropped, so a
//! transparent pixel painted its premultiplied colour, black, over the page.

use crate::color::{Ink, Plate};
use crate::font::Glyph;
use crate::{
    BlendMode, ClipPath, Context, Device, GlyphDrawMode, Image, ImageData, InterpreterCache, InterpreterSettings, Paint, PathDrawMode, SoftMask,
    interpret_page,
};
use hayro_syntax::Pdf;
use kurbo::{Affine, BezPath, Rect};

/// A square raw codestream of `components` 8-bit components with empty packets, so every sample
/// is 128. The 2 x 2 fixture has one decomposition level for reduced-resolution decoding.
fn midpoint_codestream(components: u16, side: u32) -> Vec<u8> {
    let levels = u8::from(side == 2);
    let mut out = vec![0xff, 0x4f, 0xff, 0x51]; // SOC, SIZ.
    out.extend_from_slice(&(38 + 3 * components).to_be_bytes()); // Lsiz.
    out.extend_from_slice(&0_u16.to_be_bytes()); // Rsiz.
    // Xsiz, Ysiz, XOsiz, YOsiz, XTsiz, YTsiz, XTOsiz, YTOsiz.
    for value in [side, side, 0, 0, side, side, 0, 0] {
        out.extend_from_slice(&value.to_be_bytes());
    }
    out.extend_from_slice(&components.to_be_bytes());
    for _ in 0..components {
        out.extend_from_slice(&[7, 1, 1]); // Eight bits, no subsampling.
    }
    // COD: LRCP, one layer, no component transform, 64 x 64 code blocks, reversible wavelet.
    out.extend_from_slice(&[0xff, 0x52, 0, 12, 0, 0, 0, 1, 0, levels, 4, 4, 0, 1]);
    // QCD: no quantization, one subband plus three for each decomposition level.
    out.extend_from_slice(&[0xff, 0x5c, 0, 4 + 3 * levels, 0x40, 0x40]);
    if levels == 1 {
        out.extend_from_slice(&[0x48, 0x48, 0x50]);
    }
    out.extend_from_slice(&[0xff, 0x90, 0, 10, 0, 0]); // SOT, tile zero.
    // Psot: the SOT segment, SOD and an empty packet per component and resolution.
    let packets = u32::from(components) * (1 + u32::from(levels));
    out.extend_from_slice(&(14 + packets).to_be_bytes());
    out.extend_from_slice(&[0, 1, 0xff, 0x93]); // One tile part, SOD.
    out.extend(core::iter::repeat_n(0, packets as usize));
    out.extend_from_slice(&[0xff, 0xd9]); // EOC.
    out
}

/// A page that draws a square midpoint image with `keys` in its dictionary and, when given,
/// an external one-pixel `/SMask` at `external_opacity` with a zero `/Matte`.
fn pdf(components: u16, keys: &str, external_opacity: Option<u8>, side: u32) -> Pdf {
    let Some(opacity) = external_opacity else { return pdf_with_mask(components, keys, None, side) };
    let mut mask =
        b"<< /Type /XObject /Subtype /Image /Width 1 /Height 1 /ColorSpace /DeviceGray /BitsPerComponent 8 /Matte [0] /Length 1 >>\nstream\n"
            .to_vec();
    mask.push(opacity);
    mask.extend_from_slice(b"\nendstream");
    pdf_with_mask(components, &format!("{keys} /SMask 6 0 R"), Some(mask), side)
}

/// The same page with `mask` as object 6, for `keys` to name.
fn pdf_with_mask(components: u16, keys: &str, mask: Option<Vec<u8>>, side: u32) -> Pdf {
    let codestream = midpoint_codestream(components, side);
    let mut image =
        format!("<< /Type /XObject /Subtype /Image /Width {side} /Height {side} {keys} /Filter /JPXDecode /Length {} >>\nstream\n", codestream.len())
            .into_bytes();
    image.extend_from_slice(&codestream);
    image.extend_from_slice(b"\nendstream");
    pdf_with_image(image, mask)
}

/// A page that draws object 5, `image`, with `mask` as object 6.
fn pdf_with_image(image: Vec<u8>, mask: Option<Vec<u8>>) -> Pdf {
    let content = "q 20 0 0 20 10 10 cm /Im1 Do Q";
    let mut bodies: Vec<Vec<u8>> = vec![
        b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
        b"<< /Type /Pages /Count 1 /Kids [3 0 R] >>".to_vec(),
        b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 40 40] /Contents 4 0 R /Resources << /XObject << /Im1 5 0 R >> >> >>".to_vec(),
        format!("<< /Length {} >>\nstream\n{content}\nendstream", content.len()).into_bytes(),
    ];
    bodies.push(image);
    bodies.extend(mask);

    let mut out = b"%PDF-1.7\n".to_vec();
    let mut offsets = Vec::new();
    for (i, body) in bodies.iter().enumerate() {
        offsets.push(out.len());
        out.extend_from_slice(format!("{} 0 obj\n", i + 1).as_bytes());
        out.extend_from_slice(body);
        out.extend_from_slice(b"\nendobj\n");
    }
    let xref = out.len();
    out.extend_from_slice(format!("xref\n0 {}\n0000000000 65535 f \n", bodies.len() + 1).as_bytes());
    for offset in offsets {
        out.extend_from_slice(format!("{offset:010} 00000 n \n").as_bytes());
    }
    out.extend_from_slice(format!("trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n", bodies.len() + 1).as_bytes());
    Pdf::new(out).expect("synthetic pdf")
}

/// The decoded image width, first color sample, and its opacity, if any.
#[derive(Default)]
struct Decoded {
    target: Option<(u32, u32)>,
    width: Option<u32>,
    pixel: Option<(u8, Option<u8>)>,
}

impl<'a> Device<'a> for Decoded {
    fn set_soft_mask(&mut self, _: Option<SoftMask<'a>>) {}

    fn set_blend_mode(&mut self, _: BlendMode) {}

    fn draw_path(&mut self, _: &BezPath, _: Affine, _: &Paint<'a>, _: &PathDrawMode) {}

    fn push_clip_path(&mut self, _: &ClipPath) {}

    fn push_transparency_group(&mut self, _: f32, _: Option<SoftMask<'a>>, _: BlendMode) {}

    fn draw_glyph(&mut self, _: &Glyph<'a>, _: Affine, _: Affine, _: &Paint<'a>, _: &GlyphDrawMode) {}

    fn draw_image(&mut self, image: Image<'a, '_>, _: Affine) {
        if let Image::Raster(raster) = image {
            let target = self.target;
            raster.with_rgba(
                |image, alpha| {
                    let color = match &image {
                        ImageData::Rgb(rgb) => rgb.data[0],
                        ImageData::Luma(luma) => luma.data[0],
                    };
                    self.width = Some(image.width());
                    self.pixel = Some((color, alpha.map(|a| a.data[0])));
                },
                target,
            );
        }
    }

    fn pop_clip_path(&mut self) {}

    fn pop_transparency_group(&mut self) {}
}

/// What the image's inks decode to through [`RasterImage::with_inks`](crate::RasterImage::with_inks):
/// the first pixel's last ink (black for process inks), and its opacity, if any.
#[derive(Default)]
struct Inks(Option<(u8, Option<u8>)>);

impl<'a> Device<'a> for Inks {
    fn set_soft_mask(&mut self, _: Option<SoftMask<'a>>) {}

    fn set_blend_mode(&mut self, _: BlendMode) {}

    fn draw_path(&mut self, _: &BezPath, _: Affine, _: &Paint<'a>, _: &PathDrawMode) {}

    fn push_clip_path(&mut self, _: &ClipPath) {}

    fn push_transparency_group(&mut self, _: f32, _: Option<SoftMask<'a>>, _: BlendMode) {}

    fn draw_glyph(&mut self, _: &Glyph<'a>, _: Affine, _: Affine, _: &Paint<'a>, _: &GlyphDrawMode) {}

    fn draw_image(&mut self, image: Image<'a, '_>, _: Affine) {
        if let Image::Raster(raster) = image {
            raster.with_inks(None, |inks| {
                self.0 = Some((inks.samples[inks.space.len() - 1], inks.alpha.map(|a| a.data[0])));
            });
        }
    }

    fn pop_clip_path(&mut self) {}

    fn pop_transparency_group(&mut self) {}
}

/// Draws an image, spends what the page may still decode of JBIG2, as other images would, then
/// draws it again and takes its inks.
#[derive(Default)]
struct PastTheAllowance {
    target: Option<(u32, u32)>,
    /// Whether the allowance is spent before the first draw too.
    spent_before: bool,
    first: Option<(u8, Option<u8>)>,
    again: Option<(u8, Option<u8>)>,
    inks: Option<(u8, Option<u8>)>,
}

impl<'a> Device<'a> for PastTheAllowance {
    fn set_soft_mask(&mut self, _: Option<SoftMask<'a>>) {}

    fn set_blend_mode(&mut self, _: BlendMode) {}

    fn draw_path(&mut self, _: &BezPath, _: Affine, _: &Paint<'a>, _: &PathDrawMode) {}

    fn push_clip_path(&mut self, _: &ClipPath) {}

    fn push_transparency_group(&mut self, _: f32, _: Option<SoftMask<'a>>, _: BlendMode) {}

    fn draw_glyph(&mut self, _: &Glyph<'a>, _: Affine, _: Affine, _: &Paint<'a>, _: &GlyphDrawMode) {}

    fn draw_image(&mut self, image: Image<'a, '_>, _: Affine) {
        let Image::Raster(raster) = image else { return };
        let target = self.target;
        let pixel = || {
            let mut pixel = None;
            raster.with_rgba(
                |image, alpha| {
                    let color = match &image {
                        ImageData::Rgb(rgb) => rgb.data[0],
                        ImageData::Luma(luma) => luma.data[0],
                    };
                    pixel = Some((color, alpha.map(|a| a.data[0])));
                },
                target,
            );
            pixel
        };
        if self.spent_before {
            hayro_syntax::set_page_jbig2_work(0);
        }
        self.first = pixel();
        hayro_syntax::set_page_jbig2_work(0);
        self.again = pixel();
        raster.with_inks(None, |inks| {
            self.inks = Some((inks.samples[inks.space.len() - 1], inks.alpha.map(|a| a.data[0])));
        });
    }

    fn pop_clip_path(&mut self) {}

    fn pop_transparency_group(&mut self) {}
}

/// Draws the page's image into `device`.
fn draw<'a>(pdf: &'a Pdf, device: &mut impl Device<'a>) {
    draw_with(pdf, InterpreterSettings::default(), device);
}

fn draw_with<'a>(pdf: &'a Pdf, settings: InterpreterSettings, device: &mut impl Device<'a>) {
    let cache = InterpreterCache::new();
    let mut ctx = Context::new(Affine::IDENTITY, Rect::new(0.0, 0.0, 40.0, 40.0), &cache, pdf.xref(), settings);
    interpret_page(&pdf.pages()[0], &mut ctx, device);
}

/// The color and opacity the page's image decodes to.
fn decoded(components: u16, keys: &str, external_opacity: Option<u8>) -> (u8, Option<u8>) {
    let pdf = pdf(components, keys, external_opacity, 1);
    let mut device = Decoded::default();
    draw(&pdf, &mut device);
    device.pixel.unwrap_or_else(|| panic!("{keys}: the image is drawn and decodes"))
}

/// The first pixel's last ink and the opacity the page's image decodes to.
fn inks(components: u16, keys: &str, external_opacity: Option<u8>) -> (u8, Option<u8>) {
    let pdf = pdf(components, keys, external_opacity, 1);
    let mut device = Inks::default();
    draw(&pdf, &mut device);
    device.0.unwrap_or_else(|| panic!("{keys}: the image's inks decode"))
}

fn close(actual: u8, expected: u8) -> bool {
    actual.abs_diff(expected) <= 2
}

#[test]
fn a_jpx_image_with_premultiplied_opacity_is_drawn_through_it() {
    for (components, colour_space) in [(4, "/ColorSpace /DeviceRGB"), (2, "/ColorSpace /DeviceGray")] {
        // Premultiplied: colour 128 at opacity 128/255 is white at half opacity.
        let (colour, alpha) = decoded(components, &format!("{colour_space} /SMaskInData 2"), None);
        assert!(close(colour, 255) && alpha == Some(128), "{colour_space}, /SMaskInData 2: {colour} at {alpha:?}");
        // Unchanged: straight opacity is grey 128 at half opacity, and without /SMaskInData the
        // opacity channel is not used.
        let (colour, alpha) = decoded(components, &format!("{colour_space} /SMaskInData 1"), None);
        assert!(close(colour, 128) && alpha == Some(128), "{colour_space}, /SMaskInData 1: {colour} at {alpha:?}");
        let (colour, alpha) = decoded(components, colour_space, None);
        assert!(close(colour, 128) && alpha.is_none(), "{colour_space}, no /SMaskInData: {colour} at {alpha:?}");
    }
}

/// The opacity in the data is the soft mask of an image that has an `/SMask` too. The `/Matte` of
/// that one would otherwise change the colours, and its opacity, 64, replace the embedded 128. In
/// CalGray the matte is removed on another path.
#[test]
fn opacity_in_the_data_replaces_an_external_soft_mask() {
    for (space, white) in [("/DeviceGray", 255), ("[/CalGray << /WhitePoint [1 1 1] /Gamma 1 >>]", 255)] {
        for (value, straight) in [(1, true), (2, false)] {
            let keys = format!("/ColorSpace {space} /SMaskInData {value}");
            let with_mask = decoded(2, &keys, Some(64));
            assert_eq!(with_mask, decoded(2, &keys, None), "{keys}");
            assert_eq!(with_mask.1, Some(128), "{keys}");
            assert_eq!(close(with_mask.0, white), !straight, "{keys}: {}", with_mask.0);
            assert_eq!(inks(2, &keys, Some(64)), inks(2, &keys, None), "{keys}");
        }
    }
}

/// The samples of an Indexed image are not colours, so they are not divided by the opacity. The
/// palette holds 100 at index 128 and 0 at every other one.
#[test]
fn palette_indices_are_not_divided_by_the_opacity() {
    let palette = format!("{}64{}", "00".repeat(128), "00".repeat(127));
    for value in [1, 2] {
        let keys = format!("/ColorSpace [/Indexed /DeviceGray 255 <{palette}>] /SMaskInData {value}");
        assert_eq!(decoded(2, &keys, None), (100, Some(128)), "/SMaskInData {value}");
    }
}

/// The first sample of an image of 16-bit indices is 100, which is 0 in 8 bits. The palette holds 10 at
/// index 100, 200 at index 101 and 255 at every other one. `/BitsPerComponent` has no effect on a
/// JPEG 2000 image (ISO 32000-2 §7.4.9), and neither does the size at which it is drawn. The same data
/// with a depth of 17 bits has the index 32868, which is past the palette and takes its last color.
#[test]
fn palette_indices_deeper_than_8_bits_choose_their_own_color() {
    // OpenJPEG, without loss, from the 2 x 2 samples 100, 101, 7 and 250.
    let mut codestream = [
        &[0xff, 0x4f, 0xff, 0x51, 0, 41, 0, 0, 0, 0, 0, 2, 0, 0, 0, 2, 0, 0, 0, 0, 0, 0, 0, 0][..],
        &[0, 0, 0, 2, 0, 0, 0, 2, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 15, 1, 1],
        &[0xff, 0x52, 0, 12, 0, 0, 0, 1, 0, 1, 4, 4, 0, 1, 0xff, 0x5c, 0, 7, 0x40, 0x80, 0x88, 0x88, 0x90],
        &[0xff, 0x90, 0, 10, 0, 0, 0, 0, 0, 39, 0, 1, 0xff, 0x93],
        &[0xcf, 0xfc, 0x30, 0x0c, 0x09, 0xf4, 0x7f, 0xc0, 0x07, 0xda, 0x05, 0x00, 0x07, 0xce, 0x0a, 0x00],
        &[0x3f, 0x00, 0x20, 0x00, 0x6f, 0x00, 0x1f, 0x00, 0x6d, 0xff, 0xd9],
    ]
    .concat();
    let palette = format!("{}0ac8{}", "ff".repeat(100), "ff".repeat(154));
    let keys = ["", "/BitsPerComponent 8", "/BitsPerComponent 16"];
    for (depth, bits, color) in keys.into_iter().flat_map(|depth| [(depth, 16, 10), (depth, 17, 255)]) {
        // The depth less one, in the SIZ marker segment.
        codestream[42] = bits - 1;
        let mut image = format!(
            "<< /Type /XObject /Subtype /Image /Width 2 /Height 2 {depth} /ColorSpace [/Indexed /DeviceGray 255 <{palette}>] /Filter /JPXDecode /Length {} >>\nstream\n",
            codestream.len()
        )
        .into_bytes();
        image.extend_from_slice(&codestream);
        image.extend_from_slice(b"\nendstream");
        let pdf = pdf_with_image(image, None);
        for target in [None, Some((1, 1))] {
            let mut device = Decoded { target, ..Default::default() };
            draw(&pdf, &mut device);
            assert_eq!((device.width, device.pixel), (Some(2), Some((color, None))), "{depth} {bits} {target:?}");
        }
        let mut device = Inks::default();
        draw(&pdf, &mut device);
        assert_eq!(device.0, Some((color, None)), "{depth} {bits}: the inks");
    }
}

/// `/SMaskInData` on data without opacity leaves the image its other masks: here a colour key that
/// hides the only sample.
#[test]
fn data_without_opacity_leaves_the_other_masks() {
    for value in 0..=2 {
        let keys = format!("/ColorSpace /DeviceGray /Mask [128 128] /SMaskInData {value}");
        assert_eq!(decoded(1, &keys, None), (128, Some(0)), "/SMaskInData {value}");
    }
}

/// A colour key holds sample values before `/Decode` (ISO 32000-2 §8.9.6.4), so it hides the sample
/// 128 however `/Decode` maps it, and 127, what 128 is inverted to, hides nothing. The image and
/// its inks have the same opacity.
#[test]
fn a_color_key_is_matched_before_the_decode_array() {
    for (components, space) in [(1, "/DeviceGray"), (3, "/DeviceRGB"), (4, "/DeviceCMYK")] {
        let repeated = |pair: &str| vec![pair; usize::from(components)].join(" ");
        for range in ["0 1", "1 0", "0 0.5"] {
            for (key, opacity) in [("128 128", 0), ("127 127", 255)] {
                for value in 0..=2 {
                    let keys = format!("/ColorSpace {space} /Decode [{}] /Mask [{}] /SMaskInData {value}", repeated(range), repeated(key));
                    assert_eq!(decoded(components, &keys, None).1, Some(opacity), "{keys}");
                    assert_eq!(inks(components, &keys, None).1, Some(opacity), "{keys}");
                }
            }
        }
    }
    // The drawn sample itself is still inverted.
    let keys = "/ColorSpace /DeviceGray /Decode [1 0] /Mask [128 128] /SMaskInData 1";
    assert_eq!(decoded(1, keys, None), (127, Some(0)));
}

#[test]
fn data_without_opacity_uses_an_external_soft_mask_and_its_matte() {
    for value in [1, 2] {
        for mask in ["", " /Mask [128 128]"] {
            let keys = format!("/ColorSpace /DeviceGray /SMaskInData {value}{mask}");
            assert_eq!(decoded(1, &keys, Some(64)), (255, Some(64)), "{keys}");
        }
    }
}

/// PdfCraft patch (73): a JBIG2 mask that a limit refuses, here for its size, takes the image with
/// it, and its inks too: without the mask they would cover what it hides. Any other mask that does
/// not decode leaves both as they are, and so does one that the opacity in the data replaces.
#[test]
fn a_mask_that_a_limit_refuses_takes_the_image_and_its_inks() {
    let both = |components, keys: &str, filter: &str| {
        let mask = format!(
            "<< /Type /XObject /Subtype /Image /Width 100000 /Height 100000 /ColorSpace /DeviceGray /BitsPerComponent 1 /Filter /{filter} /Length 1 >>\nstream\n0\nendstream"
        );
        let pdf = pdf_with_mask(components, keys, Some(mask.into_bytes()), 1);
        let (mut drawn, mut inks) = (Decoded::default(), Inks::default());
        draw(&pdf, &mut drawn);
        draw(&pdf, &mut inks);
        (drawn.pixel, inks.0)
    };
    for name in ["SMask", "Mask"] {
        for value in 0..=2 {
            let keys = format!("/ColorSpace /DeviceGray /SMaskInData {value} /{name} 6 0 R");
            assert_eq!(both(1, &keys, "JBIG2Decode"), (None, None), "{keys}");
            let opaque = Some((128, None));
            assert_eq!(both(1, &keys, "FlateDecode"), (opaque, opaque), "{keys}");
        }
        let keys = format!("/ColorSpace /DeviceGray /SMaskInData 1 /{name} 6 0 R");
        let embedded = Some((128, Some(128)));
        assert_eq!(both(2, &keys, "JBIG2Decode"), (embedded, embedded), "{keys}");
    }
}

/// An 8 x 4 image object with `keys` whose JBIG2 page is all black or all white.
fn jbig2_image(keys: &str, black: bool) -> Vec<u8> {
    // The page information segment (ITU-T T.88 section 7.4.8), whose flags hold the default pixel.
    let mut page = vec![0, 0, 0, 0, 48, 0, 1, 0, 0, 0, 19, 0, 0, 0, 8, 0, 0, 0, 4];
    page.extend_from_slice(&[0; 8]);
    page.extend_from_slice(&[u8::from(black) << 2, 0, 0]);
    let mut image = format!(
        "<< /Type /XObject /Subtype /Image /Width 8 /Height 4 {keys} /BitsPerComponent 1 /Filter /JBIG2Decode /Length {} >>\nstream\n",
        page.len()
    )
    .into_bytes();
    image.extend_from_slice(&page);
    image.extend_from_slice(b"\nendstream");
    image
}

/// An image that is drawn again from what was decoded has its inks too, once the page has nothing
/// left for JBIG2, and one that was never decoded has neither.
#[test]
fn an_image_drawn_past_the_jbig2_allowance_keeps_its_inks() {
    let mut pages = Vec::new();
    for name in ["SMask", "Mask"] {
        for (black, opacity) in [(true, 0), (false, 255)] {
            let mask = jbig2_image("/ColorSpace /DeviceGray", black);
            let keys = format!("/ColorSpace /DeviceGray /{name} 6 0 R");
            let page = pdf_with_mask(1, &keys, Some(mask), 2);
            pages.push((format!("{keys}, black: {black}"), page, (128, Some(opacity))));
        }
    }
    for (space, dark, light) in [("/DeviceGray", 0, 255), ("[/Indexed /DeviceGray 1 <1464>]", 20, 100)] {
        for (black, color) in [(true, dark), (false, light)] {
            let image = jbig2_image(&format!("/ColorSpace {space}"), black);
            pages.push((format!("{space}, black: {black}"), pdf_with_image(image, None), (color, None)));
        }
    }
    for (name, page, expected) in &pages {
        // Drawn at one pixel, the larger mask is averaged down, and the image is a smaller one.
        for target in [None, Some((1, 1))] {
            for spent_before in [false, true] {
                let mut device = PastTheAllowance { target, spent_before, ..PastTheAllowance::default() };
                draw(page, &mut device);
                let expected = (!spent_before).then_some(*expected);
                assert_eq!((device.first, device.again, device.inks), (expected, expected, expected), "{name} at {target:?}");
            }
        }
    }
}

/// On a plate, where the decoded image is not kept, one drawn again past the allowance is still
/// drawn, as it is on the composite page.
#[test]
fn an_image_drawn_past_the_jbig2_allowance_stays_on_its_plate() {
    let mask = jbig2_image("/ColorSpace /DeviceGray", true);
    let masked = pdf_with_mask(1, "/ColorSpace /DeviceGray /SMask 6 0 R", Some(mask), 2);
    let image = pdf_with_image(jbig2_image("/ColorSpace /DeviceGray", true), None);
    for (page, opacity) in [(&masked, Some(0)), (&image, None)] {
        for target in [None, Some((1, 1))] {
            let plate = Plate { ink: Ink::Black, overprint: false, simulation: None, spots_as_process: false };
            let settings = InterpreterSettings { plate: Some(plate), ..InterpreterSettings::default() };
            let mut device = PastTheAllowance { target, ..PastTheAllowance::default() };
            draw_with(page, settings, &mut device);
            assert_eq!(device.first.map(|(_, opacity)| opacity), Some(opacity), "at {target:?}");
            assert_eq!(device.again, device.first, "at {target:?}");
        }
    }
}

#[test]
fn data_without_opacity_keeps_full_resolution_for_a_color_key_mask() {
    for value in [1, 2] {
        for (mask, width) in [("", 1), (" /Mask [128 128]", 2)] {
            let keys = format!("/ColorSpace /DeviceGray /SMaskInData {value}{mask}");
            let pdf = pdf(1, &keys, None, 2);
            let mut device = Decoded { target: Some((1, 1)), ..Decoded::default() };
            draw(&pdf, &mut device);
            assert_eq!(device.width, Some(width), "{keys}");
        }
    }
}

/// The colours are recovered in their own colour space, before `/Decode` and the colour
/// conversion, which are not linear. Dividing the converted colour instead makes a partly
/// transparent `/CalGray` pixel too bright.
#[test]
fn a_premultiplied_colour_is_recovered_before_colour_conversion() {
    // Sample 128 at opacity 128 is white premultiplied. `/Decode [0 0.25]` makes the recovered
    // sample 0.25, which CalGray's gamma-1 conversion draws as grey 146. Divided after the
    // conversion instead, the premultiplied 0.125 (107) comes back as 213.
    let keys = "/ColorSpace [/CalGray << /WhitePoint [1 1 1] /Gamma 1 >>] /Decode [0 0.25] /SMaskInData 2";
    let (colour, alpha) = decoded(2, keys, None);
    assert!(close(colour, 146) && alpha == Some(128), "{colour} at {alpha:?}");
}

/// The inks of `RasterImage::with_inks` are recovered from the premultiplied samples too, the
/// same as the colours, so a flattened partly transparent pixel matches the drawn one.
#[test]
fn a_premultiplied_image_s_inks_are_recovered() {
    // Premultiplied 128 at opacity 128 is white: gray 255 kept as its own ink (the 8-bit path),
    // and no black once DeviceRGB is converted to process inks. Straight opacity leaves grey 128.
    for (components, colour_space, white) in [(2, "/ColorSpace /DeviceGray", 255), (4, "/ColorSpace /DeviceRGB", 0)] {
        let (ink, alpha) = inks(components, &format!("{colour_space} /SMaskInData 2"), None);
        assert!(close(ink, white) && alpha == Some(128), "{colour_space}, /SMaskInData 2: {ink} at {alpha:?}");
        let (ink, alpha) = inks(components, &format!("{colour_space} /SMaskInData 1"), None);
        assert!(!close(ink, white) && alpha == Some(128), "{colour_space}, /SMaskInData 1: {ink} at {alpha:?}");
    }

    // Through `/Decode`: recovered to 255 before `/Decode [0 0.25]` maps it to 0.25, the same ink
    // as straight 128 under `/Decode [0 0.5]`. Recovering after `/Decode`, or not at all, differs.
    let calgray = "/ColorSpace [/CalGray << /WhitePoint [1 1 1] /Gamma 1 >>]";
    let (premultiplied, alpha) = inks(2, &format!("{calgray} /Decode [0 0.25] /SMaskInData 2"), None);
    let (straight, _) = inks(2, &format!("{calgray} /Decode [0 0.5] /SMaskInData 1"), None);
    assert!(close(premultiplied, straight) && alpha == Some(128), "{premultiplied} at {alpha:?}, straight {straight}");

    // The ignored external /SMask's /Matte is not applied to the recovered inks.
    let (ink, alpha) = inks(2, "/ColorSpace /DeviceGray /SMaskInData 2", Some(64));
    assert!(close(ink, 255) && alpha == Some(128), "with an external /SMask: {ink} at {alpha:?}");
}
