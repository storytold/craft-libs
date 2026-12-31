#![cfg(all(feature = "raster", feature = "test-support"))]
#![allow(clippy::unwrap_used)]

//! Text that one operator fills and strokes (text rendering modes 2 and 6) is a knockout group, as a
//! path is: the stroke replaces the fill below it instead of mixing with it (ISO 32000-2 §11.7.4.4).

use craft_pdf::{
    open_slice,
    raster::{self, Options, RenderCache},
    testing::Pdf,
};

/// The colors along the middle row of an 80 x 80 pt white page on which `show` shows text in the
/// graphics state `state`, one for each run of 3 pixels or more. The page is within the height of the
/// letter `I`, whose stem is 38 pt wide or so, and the stroke is 16 pt wide, half of it over the stem.
fn colors(state: &str, show: &str) -> Vec<[u8; 3]> {
    let none = "[/Separation /None /DeviceGray << /FunctionType 2 /Domain [0 1] /C0 [1] /C1 [0] /N 1 >>]";
    let resources = format!(
        "/Font << /F1 << /Type /Font /Subtype /Type1 /BaseFont /Helvetica >> >> /ExtGState << /G << {state} >> >> \
         /ColorSpace << /No {none} /RgbCells [/Pattern /DeviceRGB] /NoCells [/Pattern {none}] /NoTable [/Indexed {none} 1 <00FF>] >> /Pattern << /Cells 5 0 R /Blank 6 0 R /Letters 7 0 R >>"
    );
    let letters = "/PatternType 1 /PaintType 2 /TilingType 1 /BBox [0 0 80 80] /XStep 80 /YStep 80 \
                   /Resources << /Font << /F1 << /Type /Font /Subtype /Type1 /BaseFont /Helvetica >> >> >>";
    let blank =
        format!("/PatternType 1 /PaintType 1 /TilingType 1 /BBox [0 0 80 80] /XStep 80 /YStep 80 /Resources << /ColorSpace << /No {none} >> >>");
    let cells = "/PatternType 1 /PaintType 2 /TilingType 1 /BBox [0 0 80 80] /XStep 80 /YStep 80 /Resources << >>";
    let pdf = Pdf::new()
        .obj("<< /Type /Catalog /Pages 2 0 R >>")
        .obj("<< /Type /Pages /Kids [3 0 R] /Count 1 >>")
        .obj(format!("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 80 80] /Contents 4 0 R /Resources << {resources} >> >>"))
        .stream("", format!("/G gs 1 0 0 rg 0 0 1 RG 16 w BT /F1 400 Tf -16 -100 Td {show} ET"))
        .stream(cells, "0 0 80 80 re f")
        .stream(&blank, "/No cs 1 scn 0 0 80 80 re f /No CS 1 SCN 80 w 0 40 m 80 40 l S")
        .stream(letters, "BT /F1 400 Tf -16 -100 Td (I) Tj ET")
        .build();
    let pdf = open_slice(&pdf, None).unwrap();
    let options = Options { background: [255; 4], ..Default::default() };
    let raster = raster::render(&pdf.pages()[0], &RenderCache::new(), &Default::default(), &options).unwrap();
    let row = &raster.bytes().as_chunks::<4>().0[40 * 80..41 * 80];
    row.chunk_by(|a, b| near(&a[..3], &b[..3])).filter(|run| run.len() >= 3).map(|run| [run[1][0], run[1][1], run[1][2]]).collect()
}

/// Whether two colors are the same, but for the rounding of a few steps to 8 bits.
fn near(a: &[u8], b: &[u8]) -> bool {
    a.iter().zip(b).all(|(a, b)| a.abs_diff(*b) <= 2)
}

/// From left to right the row crosses the page, the stroke of the stem, its fill, the other stroke and
/// the page. A half is 128 of 255.
#[cfg_attr(target_arch = "wasm32", wasm_bindgen_test::wasm_bindgen_test)]
#[cfg_attr(not(target_arch = "wasm32"), test)]
fn a_see_through_stroke_of_text_replaces_the_fill_below_it() {
    const HALF: &str = "/ca 0.5 /CA 0.5";
    const HALF_RED: [u8; 3] = [255, 127, 127];
    const HALF_BLUE: [u8; 3] = [127, 127, 255];
    // The second letter is on the first one: the space between them takes back the advance.
    let twice = "2 Tr [(I) 278 (I)] TJ";
    let half_off = "/ca 0.5 /CA 0.5 /TK false";
    let cases = [
        (HALF, "2 Tr (I) Tj", HALF_BLUE, HALF_RED),
        (HALF, "6 Tr (I) Tj", HALF_BLUE, HALF_RED),
        // Each keeps its own opacity.
        ("/ca 1 /CA 0.5", "2 Tr (I) Tj", HALF_BLUE, [255, 0, 0]),
        ("/ca 0.5 /CA 1", "2 Tr (I) Tj", [0, 0, 255], HALF_RED),
        // The two blend with the page, not with each other.
        ("/BM /Multiply", "2 Tr (I) Tj", [0, 0, 255], [255, 0, 0]),
        // The letters of an operator are one object with text knockout on, and one each with it off.
        (HALF, twice, HALF_BLUE, HALF_RED),
        (half_off, "2 Tr (I) Tj", HALF_BLUE, HALF_RED),
        (half_off, twice, [63, 63, 255], [255, 63, 63]),
    ];
    let mut wrong = vec![];
    for (state, show, stroke, fill) in cases {
        let got = colors(state, show);
        let want = [[255; 3], stroke, fill, stroke, [255; 3]];
        if got.len() != want.len() || got.iter().zip(&want).any(|(a, b)| !near(a, b)) {
            wrong.push(format!("{state}: {show}: {got:?}, expected {want:?}"));
        }
    }
    assert_eq!(wrong, Vec::<String>::new());
}

/// The cell of an uncolored pattern shows the letter in the color the pattern is used with, and not at all in the
/// `None` colorant (ISO 32000-2 §8.7.3.3).
#[cfg_attr(target_arch = "wasm32", wasm_bindgen_test::wasm_bindgen_test)]
#[cfg_attr(not(target_arch = "wasm32"), test)]
fn text_in_an_uncolored_cell_takes_the_color_of_the_pattern() {
    let page = [255; 3];
    for (paint, want) in [
        ("/RgbCells cs 1 0 0 /Letters scn", vec![page, [255, 0, 0], page]),
        ("/RgbCells cs 0 0 1 /Letters scn", vec![page, [0, 0, 255], page]),
        ("/NoCells cs 1 /Letters scn", vec![page]),
    ] {
        assert_eq!(colors("", &format!("ET {paint} 0 0 80 80 re f BT")), want, "{paint}");
    }
}

/// A stroke in the `None` colorant, in an uncolored pattern in it, in a pattern whose cell is in it or in
/// a palette of it paints nothing, so it takes away none of the fill below it.
#[cfg_attr(target_arch = "wasm32", wasm_bindgen_test::wasm_bindgen_test)]
#[cfg_attr(not(target_arch = "wasm32"), test)]
fn a_stroke_without_a_colorant_keeps_the_fill_below_it() {
    let state = "/ca 0.5 /CA 0.5";
    let filled = colors(state, "0 Tr (I) Tj");
    assert_eq!(filled.len(), 3, "the page, the stem and the page: {filled:?}");
    for stroke in ["/No CS 1 SCN", "/NoCells CS 1 /Cells SCN", "/Pattern CS /Blank SCN", "/NoTable CS 1 SCN"] {
        // The last one strokes a second letter, in an operator of its own, on the first one.
        for show in ["2 Tr (I) Tj", "2 Tr [(I) 278 (I)] TJ", "2 Tr [(I) 278] TJ 1 Tr (I) Tj"] {
            let got = colors(state, &format!("{stroke} {show}"));
            assert_eq!(got.len(), filled.len(), "{stroke} {show}: {got:?}");
            assert!(got.iter().zip(&filled).all(|(a, b)| near(a, b)), "{stroke} {show}: {got:?}, expected {filled:?}");
        }
    }
}
