//! Two character codes can show one glyph with widths of their own. A font that stands in for one the
//! PDF doesn't embed fits the glyph to the width of each code.

use super::vertical_forms::TINY_GLYF;
use craft_pdf::interpret::InterpreterSettings;
use craft_pdf::interpret::font::FontData;
use craft_pdf::raster::{self, Options, RenderCache};
use std::sync::Arc;

const SIZE: usize = 100;

/// The pixels of a page with `content`, which shows text in a font with the entries `font`. Every
/// glyph of the font that stands in for it is 1000 units wide.
fn render(font: &str, content: &str) -> Vec<u8> {
    let pdf = format!(
        "%PDF-1.7
1 0 obj << /Type /Catalog /Pages 2 0 R >> endobj
2 0 obj << /Type /Pages /Kids [3 0 R] /Count 1 >> endobj
3 0 obj << /Type /Page /Parent 2 0 R /MediaBox [0 0 {SIZE} {SIZE}] /Contents 4 0 R /Resources << /Font << /F1 5 0 R >> >> >> endobj
4 0 obj << /Length {} >> stream
{content}
endstream endobj
5 0 obj << /Type /Font {font} >> endobj
trailer << /Root 1 0 R >>
%%EOF",
        content.len()
    );
    let pdf = craft_pdf::open_slice(pdf.as_bytes(), None).unwrap();
    let face: FontData = Arc::new(TINY_GLYF);
    let settings = InterpreterSettings { font_resolver: Arc::new(move |_| Some((face.clone(), 0))), ..Default::default() };
    let options = Options { background: [255; 4], ..Default::default() };
    raster::render(&pdf.pages()[0], &RenderCache::new(), &settings, &options).unwrap().bytes().to_vec()
}

/// A composite font with the width entries `widths`. Adobe-Japan1 has the letter A as CID 34 and,
/// half as wide as a kanji, as CID 264.
fn composite(widths: &str) -> String {
    format!(
        "/Subtype /Type0 /BaseFont /Ryumin-Light /Encoding /Identity-H /DescendantFonts [<< /Type /Font /Subtype /CIDFontType0
  /BaseFont /Ryumin-Light /CIDSystemInfo << /Registry (Adobe) /Ordering (Japan1) /Supplement 2 >> {widths} >>]"
    )
}

/// A simple font whose codes 1 and 2 are both the letter A, with the widths `widths`.
fn simple(subtype: &str, name: &str, widths: &str) -> String {
    format!("/Subtype /{subtype} /BaseFont /{name} /FirstChar 1 /LastChar 2 /Widths [{widths}] /Encoding << /Differences [1 /A /A] >>")
}

/// How many columns of the page have ink.
fn ink_width(pixels: &[u8]) -> usize {
    (0..SIZE).filter(|x| (0..SIZE).any(|y| pixels[(y * SIZE + x) * 4] < 255)).count()
}

/// The second code is drawn as wide as on a page without the first one.
#[cfg_attr(target_arch = "wasm32", wasm_bindgen_test::wasm_bindgen_test)]
#[cfg_attr(not(target_arch = "wasm32"), test)]
fn codes_that_share_a_glyph_are_drawn_with_their_own_widths() {
    for (font, [wide, narrow], mode) in [
        (composite("/W [34 [900] 264 [400]]"), ["0022", "0108"], 0),
        (simple("TrueType", "Arial", "900 400"), ["01", "02"], 0),
        (simple("Type1", "Arial", "900 400"), ["01", "02"], 1),
    ] {
        let first = format!("BT {mode} Tr /F1 200 Tf -10 60 Td <{wide}> Tj ET ");
        let second = format!("BT {mode} Tr /F1 200 Tf 40 20 Td <{narrow}> Tj ET ");
        let (first_alone, second_alone) = (render(&font, &first), render(&font, &second));
        let (wide_ink, narrow_ink) = (ink_width(&first_alone), ink_width(&second_alone));
        assert!(0 < narrow_ink && narrow_ink < wide_ink, "{font}: {narrow_ink} and {wide_ink} columns of ink");
        let darker: Vec<u8> = first_alone.iter().zip(&second_alone).map(|(a, b)| *a.min(b)).collect();
        assert!(render(&font, &(first + &second)) == darker, "{font}: one page with both");
    }
}

/// A composite font's `/DW`, a wider simple-font width, `/MissingWidth` and a simple font without
/// `/Widths` leave the outline as it is. A standard font's own metrics set the outline width
/// regardless of the PDF's `/Widths`.
#[cfg_attr(target_arch = "wasm32", wasm_bindgen_test::wasm_bindgen_test)]
#[cfg_attr(not(target_arch = "wasm32"), test)]
fn a_width_that_does_not_count_leaves_the_glyph_as_it_is() {
    let draw = |font: &str, code| render(font, &format!("BT /F1 200 Tf -10 60 Td <{code}> Tj ET"));
    let unscaled = ink_width(&draw(&simple("TrueType", "Arial", "1000"), "01"));
    let missing = simple("Type1", "Arial", "1000") + " /FontDescriptor << /MissingWidth 400 >>";
    let without_widths = "/Subtype /TrueType /BaseFont /Arial /Encoding << /Differences [1 /A /A] >>".to_owned();
    for (font, codes, narrower) in [
        (composite("/DW 400 /W [34 [1000]]"), ["0022", "0108"], false),
        (simple("TrueType", "Arial", "1000 2000"), ["01", "02"], false),
        (missing, ["01", "02"], false),
        (without_widths, ["01", "02"], false),
        (simple("Type1", "Helvetica", "1000 400"), ["01", "02"], true),
    ] {
        let [first, second] = codes.map(|code| draw(&font, code));
        let width = ink_width(&first);
        assert!(width > 0 && first == second, "{font}: {width} and {} columns of ink", ink_width(&second));
        if narrower {
            assert!(width < unscaled, "{font}: {width} columns of ink against {unscaled} unscaled");
        } else {
            assert_eq!(width, unscaled, "{font}");
        }
    }
}
