//! Which masks of an image replace the soft mask of the graphics state, and which are drawn
//! through it.
#![cfg(feature = "raster")]

use craft_pdf::{
    open_slice,
    raster::{self, Options, RenderCache},
};

/// A 40 × 40 pt page over white that sets the content `gs` and draws a 2 × 2 image over the whole
/// page, on the page or inside a form. The image is red on the top row and blue on the bottom one,
/// with `mask` in its dictionary. `/G gs` sets a soft mask of 50 % on the left half and nothing on
/// the right. Object 7 is a stencil mask and object 8 a soft mask, both of which hide the bottom row.
fn render(gs: &str, mask: &str, in_form: bool) -> Vec<u8> {
    let draw = format!("{gs} q 40 0 0 40 0 0 cm /Im Do Q");
    let (page, form) = if in_form { ("/Fm Do", draw.as_str()) } else { (draw.as_str(), "") };
    let pdf = format!(
        "%PDF-1.7
1 0 obj << /Type /Catalog /Pages 2 0 R >> endobj
2 0 obj << /Type /Pages /Kids [3 0 R] /Count 1 >> endobj
3 0 obj << /Type /Page /Parent 2 0 R /MediaBox [0 0 40 40] /Contents 4 0 R /Resources << /ExtGState << /G << /SMask << /S /Luminosity /G 5 0 R >> >> >> /XObject << /Im 6 0 R /Fm 9 0 R >> >> >> endobj
4 0 obj << /Length {} >> stream
{page}
endstream endobj
5 0 obj << /Type /XObject /Subtype /Form /BBox [0 0 40 40] /Group << /S /Transparency /CS /DeviceGray >> /Length 19 >> stream
.5 g 0 0 20 40 re f
endstream endobj
6 0 obj << /Type /XObject /Subtype /Image /Width 2 /Height 2 /ColorSpace /DeviceRGB /BitsPerComponent 8 {mask} /Filter /ASCIIHexDecode /Length 25 >> stream
FF0000FF00000000FF0000FF>
endstream endobj
7 0 obj << /Type /XObject /Subtype /Image /Width 2 /Height 2 /ImageMask true /BitsPerComponent 1 /Filter /ASCIIHexDecode /Length 5 >> stream
00C0>
endstream endobj
8 0 obj << /Type /XObject /Subtype /Image /Width 2 /Height 2 /ColorSpace /DeviceGray /BitsPerComponent 8 /Filter /ASCIIHexDecode /Length 9 >> stream
FFFF0000>
endstream endobj
9 0 obj << /Type /XObject /Subtype /Form /BBox [0 0 40 40] /Length {} >> stream
{form}
endstream endobj
trailer << /Root 1 0 R >>
%%EOF",
        page.len(),
        form.len()
    );
    let doc = open_slice(pdf.as_bytes(), None).unwrap();
    let options = Options { background: [255; 4], ..Default::default() };
    raster::render(&doc.pages()[0], &RenderCache::new(), &Default::default(), &options).unwrap().bytes().to_vec()
}

/// The RGB in the middle of the top left, top right, bottom left and bottom right of the page.
fn quarters(page: &[u8]) -> [[u8; 3]; 4] {
    [(10, 10), (30, 10), (10, 30), (30, 30)].map(|(x, y)| {
        let p = &page[(y * 40 + x) * 4..][..3];
        [p[0], p[1], p[2]]
    })
}

const WHITE: [u8; 3] = [255; 3];
/// Leaves out blue.
const COLOR_KEY: &str = "/Mask [0 0 0 0 255 255]";

#[cfg_attr(target_arch = "wasm32", wasm_bindgen_test::wasm_bindgen_test)]
#[cfg_attr(not(target_arch = "wasm32"), test)]
fn a_color_keyed_image_is_drawn_through_the_soft_mask() {
    for in_form in [false, true] {
        let [faded, ..] = quarters(&render("/G gs", "", in_form));
        let [red, _, keyed_out, _] = quarters(&render("", COLOR_KEY, in_form));
        assert!(faded != red && faded != WHITE && keyed_out == WHITE, "in a form: {in_form}");
        assert_eq!(quarters(&render("/G gs", COLOR_KEY, in_form)), [faded, WHITE, WHITE, WHITE], "in a form: {in_form}");
    }
}

#[cfg_attr(target_arch = "wasm32", wasm_bindgen_test::wasm_bindgen_test)]
#[cfg_attr(not(target_arch = "wasm32"), test)]
fn an_image_s_soft_mask_or_stencil_mask_replaces_the_soft_mask() {
    // An `/SMask` also replaces a color key beside it.
    for mask in ["/SMask 8 0 R", "/Mask 7 0 R", "/SMask 8 0 R /Mask [255 255 0 0 0 0]"] {
        let [top, .., bottom] = quarters(&render("", mask, false));
        assert!(top != WHITE && bottom == WHITE, "{mask}");
        assert_eq!(render("/G gs", mask, false), render("", mask, false), "{mask}");
    }
}
