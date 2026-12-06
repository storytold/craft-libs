//! Dark pages through the raster path: `ColorReplacement::keep_hue` and `masked_images`.
//! Adapted from storytold/pdfcraft#2643 (`raster::tests::dark_pages_*` in pdfcraft-render).
#![cfg(feature = "raster")]

use craft_pdf::interpret::InterpreterSettings;
use craft_pdf::{
    open_slice,
    raster::{self, ColorReplacement, Options, RenderCache},
};

/// Black paper and white ink: the dark pages a reader would pick for the darkest look.
fn dark(masked_images: bool) -> ColorReplacement {
    ColorReplacement { text: [255; 3], background: [0; 3], only_black: false, line_art: true, keep_hue: true, masked_images }
}

/// A one-page PDF of `width` × `height` pt with `content` and the page resources `resources`, followed by the
/// objects `objects` (numbered from 5).
fn pdf(width: u32, height: u32, content: &str, resources: &str, objects: &[&str]) -> Vec<u8> {
    let mut out = format!(
        "%PDF-1.7\n1 0 obj << /Type /Catalog /Pages 2 0 R >> endobj\n2 0 obj << /Type /Pages /Kids [3 0 R] /Count 1 >> endobj\n\
         3 0 obj << /Type /Page /Parent 2 0 R /MediaBox [0 0 {width} {height}] /Contents 4 0 R /Resources << {resources} >> >> endobj\n\
         4 0 obj << /Length {} >> stream\n{content}\nendstream endobj\n",
        content.len()
    );
    for (n, object) in objects.iter().enumerate() {
        out.push_str(&format!("{} 0 obj {object} endobj\n", n + 5));
    }
    out.push_str("trailer << /Root 1 0 R >>\n%%EOF");
    out.into_bytes()
}

/// The page rendered at `scale` with `replacement` on the dark paper: the width and the RGBA8 bytes.
fn render(pdf: &[u8], scale: f32, replacement: Option<ColorReplacement>) -> (u32, Vec<u8>) {
    let doc = open_slice(pdf, None).unwrap();
    let paper = replacement.map_or([255; 4], |r| [r.background[0], r.background[1], r.background[2], 255]);
    let options = Options { scale: [scale, scale], background: paper, color_replacement: replacement, ..Default::default() };
    let raster = raster::render(&doc.pages()[0], &RenderCache::new(), &InterpreterSettings::default(), &options).unwrap();
    (raster.width, raster.bytes().to_vec())
}

fn px((width, page): &(u32, Vec<u8>), x: u32, y: u32) -> [u8; 3] {
    let p = &page[((y * width + x) * 4) as usize..][..3];
    [p[0], p[1], p[2]]
}

/// Dark pages recolour an image with transparency (a black image with a soft mask, as an image signature is) as ink,
/// so it shows on the dark paper, and keep an opaque image (a photo, a scan) as it is; without `masked_images` both
/// keep their colours.
#[cfg_attr(not(target_arch = "wasm32"), test)]
#[cfg_attr(target_arch = "wasm32", wasm_bindgen_test::wasm_bindgen_test)]
fn dark_pages_recolour_images_with_transparency_and_keep_opaque_ones() {
    // Two black 2 × 2 images: /Im at the left is opaque, /Sig at the right has a soft mask.
    let black = "/Type /XObject /Subtype /Image /Width 2 /Height 2 /ColorSpace /DeviceRGB /BitsPerComponent 8 /Filter /ASCIIHexDecode /Length 25";
    let page = pdf(
        100,
        50,
        "q 20 0 0 20 10 15 cm /Im Do Q q 20 0 0 20 60 15 cm /Sig Do Q",
        "/XObject << /Im 5 0 R /Sig 6 0 R >>",
        &[
            &format!("<< {black} >> stream\n000000000000000000000000>\nendstream"),
            &format!("<< {black} /SMask 7 0 R >> stream\n000000000000000000000000>\nendstream"),
            "<< /Type /XObject /Subtype /Image /Width 2 /Height 2 /ColorSpace /DeviceGray /BitsPerComponent 8 /Filter /ASCIIHexDecode /Length 9 >> stream\nFFFFFFFF>\nendstream",
        ],
    );
    // Device pixels at scale 2: /Im covers 20..60 × 30..70, /Sig 120..160 × 30..70; 5, 5 is bare paper.
    let masked = render(&page, 2.0, Some(dark(true)));
    let ink = |rgb: [u8; 3]| rgb.iter().all(|&c| c > 200);
    let paper = |rgb: [u8; 3]| rgb.iter().all(|&c| c < 30);
    assert!(paper(px(&masked, 5, 5)), "the dark paper: {:?}", px(&masked, 5, 5));
    assert!(paper(px(&masked, 40, 50)), "the opaque image keeps its black: {:?}", px(&masked, 40, 50));
    assert!(ink(px(&masked, 140, 50)), "the image with transparency becomes the ink: {:?}", px(&masked, 140, 50));
    let kept = render(&page, 2.0, Some(dark(false)));
    assert!(paper(px(&kept, 140, 50)), "without masked_images it keeps its colours: {:?}", px(&kept, 140, 50));
}

/// A Multiply highlight on dark pages. Multiply only darkens, so on the dark paper the yellow band hardly showed and
/// the light text under it turned the band's dark colour. Dark pages exchange light and dark, so the band draws as
/// Screen: it lights the paper in a yellow tone and the text under it stays the ink. Reading colours by luminance
/// (`keep_hue` off) keep the content's Multiply.
#[cfg_attr(not(target_arch = "wasm32"), test)]
#[cfg_attr(target_arch = "wasm32", wasm_bindgen_test::wasm_bindgen_test)]
fn dark_pages_draw_a_multiply_highlight_as_a_light_band_over_light_text() {
    // A black bar (the text) at 100..110 under a yellow Multiply band over 15..120.
    let page = pdf(200, 100, "0 g 100 40 10 20 re f /M gs 1 1 0 rg 15 35 105 30 re f", "/ExtGState << /M << /BM /Multiply >> >>", &[]);
    let dark_page = render(&page, 1.0, Some(dark(false)));
    assert!(px(&dark_page, 150, 50).iter().all(|&c| c < 30), "the paper outside the band: {:?}", px(&dark_page, 150, 50));
    let [r, g, b] = px(&dark_page, 30, 50);
    assert!(r > 40 && g > 40 && b + 30 < r.min(g), "the band lights the paper in yellow: {r} {g} {b}");
    let [r, g, b] = px(&dark_page, 105, 50);
    assert!(r > 230 && g > 230 && b > 200, "the text under the band stays light: {r} {g} {b}");
    let by_luminance = render(&page, 1.0, Some(ColorReplacement { keep_hue: false, ..dark(false) }));
    let sum = |rgb: [u8; 3]| rgb.iter().map(|&c| u32::from(c)).sum::<u32>();
    let (kept, exchanged) = (px(&by_luminance, 105, 50), px(&dark_page, 105, 50));
    assert!(sum(kept) < sum(exchanged), "reading colours keep Multiply, which darkens the text: {kept:?} against {exchanged:?}");
}
