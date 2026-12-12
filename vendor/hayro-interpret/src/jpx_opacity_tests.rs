//! JPX opacity patch (pdfcraft #7292) tests: a JPEG 2000 image with `/SMaskInData 2` has an
//! opacity channel the colours were premultiplied by (ISO 32000-2 Table 87, T.800 Table I.16). It
//! is the image's soft mask, and the colours are divided by it again. It used to be dropped, so a
//! transparent pixel painted its premultiplied colour, black, over the page.

use crate::font::Glyph;
use crate::{
    BlendMode, ClipPath, Context, Device, GlyphDrawMode, Image, ImageData, InterpreterCache, InterpreterSettings, Paint, PathDrawMode, SoftMask,
    interpret_page,
};
use hayro_syntax::Pdf;
use kurbo::{Affine, BezPath, Rect};

/// A 1 x 1 raw codestream of `components` 8-bit components and no packet data, so every sample
/// is the midpoint, 128.
fn midpoint_codestream(components: u16) -> Vec<u8> {
    let mut out = vec![0xff, 0x4f, 0xff, 0x51]; // SOC, SIZ.
    out.extend_from_slice(&(38 + 3 * components).to_be_bytes()); // Lsiz.
    out.extend_from_slice(&0_u16.to_be_bytes()); // Rsiz.
    // Xsiz, Ysiz, XOsiz, YOsiz, XTsiz, YTsiz, XTOsiz, YTOsiz.
    for value in [1_u32, 1, 0, 0, 1, 1, 0, 0] {
        out.extend_from_slice(&value.to_be_bytes());
    }
    out.extend_from_slice(&components.to_be_bytes());
    for _ in 0..components {
        out.extend_from_slice(&[7, 1, 1]); // Eight bits, no subsampling.
    }
    // COD: LRCP, one layer, no component transform, no decomposition levels, 64 x 64 code
    // blocks, reversible wavelet. QCD: no quantization.
    out.extend_from_slice(&[0xff, 0x52, 0, 12, 0, 0, 0, 1, 0, 0, 4, 4, 0, 1]);
    out.extend_from_slice(&[0xff, 0x5c, 0, 4, 0x40, 0x40]);
    out.extend_from_slice(&[0xff, 0x90, 0, 10, 0, 0]); // SOT, tile zero.
    // Psot: the SOT segment, SOD and an empty packet for each component.
    out.extend_from_slice(&(14 + u32::from(components)).to_be_bytes());
    out.extend_from_slice(&[0, 1, 0xff, 0x93]); // One tile part, SOD.
    out.extend(core::iter::repeat_n(0, usize::from(components)));
    out.extend_from_slice(&[0xff, 0xd9]); // EOC.
    out
}

/// A page that draws `midpoint_codestream(components)` as a 1 x 1 image with `keys` in its
/// dictionary, and an external one-pixel `/SMask` at `external_opacity` with a zero `/Matte` when
/// given.
fn pdf(components: u16, keys: &str, external_opacity: Option<u8>) -> Pdf {
    let content = "q 20 0 0 20 10 10 cm /Im1 Do Q";
    let codestream = midpoint_codestream(components);
    let soft_mask = if external_opacity.is_some() { " /SMask 6 0 R" } else { "" };
    let mut bodies: Vec<Vec<u8>> = vec![
        b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
        b"<< /Type /Pages /Count 1 /Kids [3 0 R] >>".to_vec(),
        b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 40 40] /Contents 4 0 R /Resources << /XObject << /Im1 5 0 R >> >> >>".to_vec(),
        format!("<< /Length {} >>\nstream\n{content}\nendstream", content.len()).into_bytes(),
    ];
    let mut image = format!(
        "<< /Type /XObject /Subtype /Image /Width 1 /Height 1 {keys}{soft_mask} /Filter /JPXDecode /Length {} >>\nstream\n",
        codestream.len()
    )
    .into_bytes();
    image.extend_from_slice(&codestream);
    image.extend_from_slice(b"\nendstream");
    bodies.push(image);
    if let Some(opacity) = external_opacity {
        let mut mask =
            b"<< /Type /XObject /Subtype /Image /Width 1 /Height 1 /ColorSpace /DeviceGray /BitsPerComponent 8 /Matte [0] /Length 1 >>\nstream\n"
                .to_vec();
        mask.push(opacity);
        mask.extend_from_slice(b"\nendstream");
        bodies.push(mask);
    }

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

/// What the image decodes to: the first colour sample in RGB or gray, and its opacity, if any.
#[derive(Default)]
struct Decoded(Option<(u8, Option<u8>)>);

impl<'a> Device<'a> for Decoded {
    fn set_soft_mask(&mut self, _: Option<SoftMask<'a>>) {}

    fn set_blend_mode(&mut self, _: BlendMode) {}

    fn draw_path(&mut self, _: &BezPath, _: Affine, _: &Paint<'a>, _: &PathDrawMode) {}

    fn push_clip_path(&mut self, _: &ClipPath) {}

    fn push_transparency_group(&mut self, _: f32, _: Option<SoftMask<'a>>, _: BlendMode) {}

    fn draw_glyph(&mut self, _: &Glyph<'a>, _: Affine, _: Affine, _: &Paint<'a>, _: &GlyphDrawMode) {}

    fn draw_image(&mut self, image: Image<'a, '_>, _: Affine) {
        if let Image::Raster(raster) = image {
            raster.with_rgba(
                |image, alpha| {
                    let colour = match &image {
                        ImageData::Rgb(rgb) => rgb.data[0],
                        ImageData::Luma(luma) => luma.data[0],
                    };
                    self.0 = Some((colour, alpha.map(|a| a.data[0])));
                },
                None,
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

/// Draws the page's image into `device`.
fn draw<'a>(pdf: &'a Pdf, device: &mut impl Device<'a>) {
    let cache = InterpreterCache::new();
    let mut ctx = Context::new(Affine::IDENTITY, Rect::new(0.0, 0.0, 40.0, 40.0), &cache, pdf.xref(), InterpreterSettings::default());
    interpret_page(&pdf.pages()[0], &mut ctx, device);
}

/// The colour and opacity the page's image decodes to.
fn decoded(components: u16, keys: &str, external_opacity: Option<u8>) -> (u8, Option<u8>) {
    let pdf = pdf(components, keys, external_opacity);
    let mut device = Decoded::default();
    draw(&pdf, &mut device);
    device.0.unwrap_or_else(|| panic!("{keys}: the image is drawn and decodes"))
}

/// The first pixel's last ink and the opacity the page's image decodes to.
fn inks(components: u16, keys: &str, external_opacity: Option<u8>) -> (u8, Option<u8>) {
    let pdf = pdf(components, keys, external_opacity);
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

/// With `/SMaskInData` nonzero an image's `/SMask` shall be ignored (ISO 32000-2 Table 87), and
/// for `/SMaskInData 2` the embedded opacity is the soft mask. A same-size `/SMask` with a
/// `/Matte` would otherwise be applied first, dividing the recovered colours a second time and
/// taking the external mask's opacity instead of the embedded one.
#[test]
fn a_premultiplied_image_ignores_its_external_soft_mask() {
    // The embedded opacity is 128 and the external soft mask's 64.
    let (colour, alpha) = decoded(2, "/ColorSpace /DeviceGray /SMaskInData 2", Some(64));
    assert!(close(colour, 255) && alpha == Some(128), "{colour} at {alpha:?}");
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
