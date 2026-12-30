#![cfg(all(feature = "raster", feature = "test-support"))]
#![allow(clippy::unwrap_used)]

//! Shape and opacity are kept apart in a knockout group (ISO 32000-2 §11.4.6). An element of shape `f`
//! and opacity `q` leaves `(1 - f)` of what the group holds at a pixel and adds `f` times the element
//! drawn at opacity `q` over the group's initial backdrop. `AIS` (§11.6.4.3) says whether the constant
//! alpha and the soft mask belong to `f` or to `q`.
//!
//! The expected colors are computed by hand from that formula. Half coverage, `ca 0.5` and the soft mask
//! are 128 of 255, so a half is 0.502 and the rest of it 0.498.

use craft_pdf::{
    open_slice,
    raster::{self, Options, RenderCache},
    testing::Pdf,
};

const ISOLATED: &str = "/K true /I true";
const NON_ISOLATED: &str = "/K true";
const RED: [u8; 3] = [255, 0, 0];
const WHITE: [u8; 3] = [255; 3];
/// A path over the whole page, and one whose left edge is in the middle of the sampled pixel.
const FULL: &str = "0 0 20 20 re f";
const EDGE: &str = "10.5 0 9.5 20 re f";

/// A JPEG 2000 codestream of one pixel with `components` 8-bit components, which are all 128: its
/// packets are empty.
fn jpx(components: u8) -> Vec<u8> {
    // The start, and the image and tile size.
    let mut out = vec![0xff, 0x4f, 0xff, 0x51, 0, 38 + 3 * components, 0, 0];
    for side in [1_u32, 1, 0, 0, 1, 1, 0, 0] {
        out.extend(side.to_be_bytes());
    }
    out.extend([0, components]);
    for _ in 0..components {
        out.extend([7, 1, 1]);
    }
    // No wavelet level and no quantization.
    out.extend([0xff, 0x52, 0, 12, 0, 0, 0, 1, 0, 0, 4, 4, 0, 1, 0xff, 0x5c, 0, 4, 0x40, 0x40]);
    // One tile, with an empty packet for each component, and the end.
    out.extend([0xff, 0x90, 0, 10, 0, 0, 0, 0, 0, 14 + components, 0, 1, 0xff, 0x93]);
    out.extend(vec![0; usize::from(components)]);
    out.extend([0xff, 0xd9]);
    out
}

/// A 20 × 20 pt page that runs `page` and then draws `/G`, a transparency group with the attributes
/// `group` and the content `content`. Both have:
///
/// - the states `/Half` (`ca 0.5`), `/Clear` (`ca 0`), `/Shape` (alpha is shape), `/Masked` (a soft mask of a half), and
///   `/Difference` and `/Normal` for these blend modes;
/// - the groups `/Edge` (blue over [`EDGE`]), `/Faded` (blue at half opacity over the page), `/Inner`
///   (a knockout group: green, then blue over [`EDGE`]), and `/Cmyk` and `/CmykEdge` (isolated, in
///   DeviceCMYK: cyan at half opacity over the page and over [`EDGE`]);
/// - the images `/Keyed` (blue columns between columns that its color key leaves out, two to a pixel),
///   `/Soft` (blue, with an `/SMask` of a half), `/SoftFine` (the same with more samples in its mask),
///   `/Opaque` (blue, with an `/SMask` of 1) and `/Stencil` (paints everywhere), and the shading pattern
///   `/Blue`;
/// - the Type 3 font `/Glyphs`: `a` draws `/Soft`, `b` `/SoftFine` and `c` `/Opaque`, all over the page.
///   `d` draws `/Soft` over [`EDGE`], and `e` and `f` draw `/Soft` and `/Opaque` in the left 8 pt alone;
/// - the Type 3 font `/Shapes`, whose glyphs take the paint of the text (`d1`): `g` draws `/Stencil` over
///   the page and `h` in the left 8 pt alone, `i` draws `/Edge`, `j` fills and strokes the page's box, and
///   `k` draws `/Twice`, a group that fills the page two times, and then fills the left 8 pt;
/// - the JPEG 2000 images `/JpxKeyed` (its data has no opacity, and its color key leaves out all of it)
///   and `/JpxSoft` (gray, with an opacity of a half in its data), both with `/SMaskInData 1`;
/// - the tiling patterns `/Gaps` (blue in the left 8 pt of its cell alone), `/Cover` (blue all over),
///   `/Border` (blue over [`EDGE`]), `/Thin` (blue at half opacity all over) and `/Once` (as `/Thin`,
///   with steps so large that the page shows one cell).
fn file(page: &str, group: &str, content: &str) -> Vec<u8> {
    let states = "/ExtGState << /Half << /ca 0.5 >> /Clear << /ca 0 >> /Shape << /AIS true >> /Masked << /SMask << /S /Luminosity /G 6 0 R >> >> \
                  /Difference << /BM /Difference >> /Normal << /BM /Normal >> >>";
    let function = "/FunctionType 2 /Domain [0 1] /C0 [0 0 1] /C1 [0 0 1] /N 1";
    let blue = format!("/ShadingType 2 /ColorSpace /DeviceRGB /Coords [0 0 20 0] /Extend [true true] /Function << {function} >>");
    let resources = format!(
        "/Resources << {states} /Pattern << /Blue << /PatternType 2 /Shading << {blue} >> >> /Gaps 16 0 R /Cover 17 0 R \
         /Border 18 0 R /Thin 19 0 R /Once 20 0 R >> /XObject << /G 5 0 R /Edge 7 0 R /Faded 8 0 R /Inner 9 0 R /Cmyk 10 0 R \
         /Keyed 11 0 R /Soft 12 0 R /Stencil 14 0 R /CmykEdge 15 0 R /JpxKeyed 21 0 R /JpxSoft 22 0 R \
         /SoftFine 30 0 R /Opaque 32 0 R /Twice 40 0 R >> /Font << /Glyphs 23 0 R /Shapes 34 0 R >> >>"
    );
    let shapes = "/Type /Font /Subtype /Type3 /FontBBox [0 0 20 20] /FontMatrix [1 0 0 1 0 0] /FirstChar 103 /LastChar 107 \
                  /Widths [20 20 20 20 20] /Encoding << /Differences [103 /g /h /i /j /k] >> \
                  /CharProcs << /g 35 0 R /h 36 0 R /i 37 0 R /j 38 0 R /k 39 0 R >>";
    let glyphs = "/Type /Font /Subtype /Type3 /FontBBox [0 0 20 20] /FontMatrix [1 0 0 1 0 0] /FirstChar 97 /LastChar 102 \
                  /Widths [20 20 20 20 20 20] /Encoding << /Differences [97 /a /b /c /d /e /f] >> \
                  /CharProcs << /a 24 0 R /b 25 0 R /c 26 0 R /d 27 0 R /e 28 0 R /f 29 0 R >>";
    let cell = |step: u32| {
        format!(
            "/PatternType 1 /PaintType 1 /TilingType 1 /BBox [0 0 20 20] /XStep {step} /YStep {step} \
             /Resources << /ExtGState << /Half << /ca 0.5 >> >> >>"
        )
    };
    let jpx_image = "/Type /XObject /Subtype /Image /Width 1 /Height 1 /ColorSpace /DeviceGray /Filter /JPXDecode /SMaskInData 1";
    let form = |attributes: &str| format!("/Type /XObject /Subtype /Form /BBox [0 0 20 20] {resources} /Group << /S /Transparency {attributes} >>");
    let image = "/Type /XObject /Subtype /Image /BitsPerComponent 8";
    let columns = [[0, 0, 255], [255, 0, 0]].concat().repeat(20 * 40);
    Pdf::new()
        .obj("<< /Type /Catalog /Pages 2 0 R >>")
        .obj("<< /Type /Pages /Kids [3 0 R] /Count 1 >>")
        .obj(format!("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 20 20] /Contents 4 0 R {resources} >>"))
        .stream("", format!("q {page} Q /G Do"))
        .stream(&form(group), content)
        .stream("/Type /XObject /Subtype /Form /BBox [0 0 20 20] /Group << /S /Transparency /CS /DeviceGray >>", format!(".5 g {FULL}"))
        .stream(&form(""), format!("0 0 1 rg {EDGE}"))
        .stream(&form(""), format!("/Half gs 0 0 1 rg {FULL}"))
        .stream(&form(ISOLATED), format!("0 1 0 rg {EDGE} 0 0 1 rg {EDGE}"))
        .stream(&form("/I true /CS /DeviceCMYK"), format!("/Half gs 1 0 0 0 k {FULL}"))
        .stream(&format!("{image} /Width 40 /Height 40 /ColorSpace /DeviceRGB /Mask [255 255 0 0 0 0]"), columns)
        .stream(&format!("{image} /Width 1 /Height 1 /ColorSpace /DeviceRGB /SMask 13 0 R"), [0, 0, 255])
        .stream(&format!("{image} /Width 1 /Height 1 /ColorSpace /DeviceGray"), [128])
        .stream("/Type /XObject /Subtype /Image /Width 1 /Height 1 /ImageMask true /BitsPerComponent 1", [0])
        .stream(&form("/I true /CS /DeviceCMYK"), format!("/Half gs 1 0 0 0 k {EDGE}"))
        .stream(&cell(20), "0 0 1 rg 0 0 8 20 re f")
        .stream(&cell(20), format!("0 0 1 rg {FULL}"))
        .stream(&cell(20), format!("0 0 1 rg {EDGE}"))
        .stream(&cell(20), format!("/Half gs 0 0 1 rg {FULL}"))
        .stream(&cell(2_000_000_000), format!("/Half gs 0 0 1 rg {FULL}"))
        .stream(&format!("{jpx_image} /Mask [128 128]"), jpx(1))
        .stream(jpx_image, jpx(2))
        .obj(format!("<< {glyphs} {resources} >>"))
        .stream("", "20 0 d0 20 0 0 20 0 0 cm /Soft Do")
        .stream("", "20 0 d0 20 0 0 20 0 0 cm /SoftFine Do")
        .stream("", "20 0 d0 20 0 0 20 0 0 cm /Opaque Do")
        .stream("", "20 0 d0 9.5 0 0 20 10.5 0 cm /Soft Do")
        .stream("", "20 0 d0 8 0 0 20 0 0 cm /Soft Do")
        .stream("", "20 0 d0 8 0 0 20 0 0 cm /Opaque Do")
        .stream(&format!("{image} /Width 1 /Height 1 /ColorSpace /DeviceRGB /SMask 31 0 R"), [0, 0, 255])
        .stream(&format!("{image} /Width 2 /Height 2 /ColorSpace /DeviceGray"), [128; 4])
        .stream(&format!("{image} /Width 1 /Height 1 /ColorSpace /DeviceRGB /SMask 33 0 R"), [0, 0, 255])
        .stream(&format!("{image} /Width 1 /Height 1 /ColorSpace /DeviceGray"), [255])
        .obj(format!("<< {shapes} {resources} >>"))
        .stream("", "20 0 0 0 20 20 d1 20 0 0 20 0 0 cm /Stencil Do")
        .stream("", "20 0 0 0 20 20 d1 8 0 0 20 0 0 cm /Stencil Do")
        .stream("", "20 0 0 0 20 20 d1 /Edge Do")
        .stream("", "20 0 0 0 20 20 d1 0 0 20 20 re B")
        .stream("", "20 0 0 0 20 20 d1 /Twice Do 0 0 8 20 re f")
        .stream(&form(""), format!("{FULL} {FULL}"))
        .build()
}

/// The color of the pixel that [`EDGE`] covers by half, over a white page.
fn pixel(page: &str, group: &str, content: &str) -> [u8; 3] {
    pixel_within(None, page, group, content)
}

/// [`pixel`] with the render budget `max_coverage`.
fn pixel_within(max_coverage: Option<usize>, page: &str, group: &str, content: &str) -> [u8; 3] {
    let pdf = open_slice(&file(page, group, content), None).unwrap();
    let options = Options { background: [255; 4], max_coverage, ..Default::default() };
    let raster = raster::render(&pdf.pages()[0], &RenderCache::new(), &Default::default(), &options).unwrap();
    raster.bytes()[(10 * 20 + 10) * 4..][..3].try_into().unwrap()
}

/// Checks each `(content, expected)` in an isolated and in a non-isolated knockout group. Every channel
/// may be off by two, for the rounding of each step to 8 bits.
fn check(page: &str, groups: &[&str], cases: &[(String, [u8; 3])]) {
    let mut wrong = vec![];
    for group in groups {
        for (content, expected) in cases {
            let got = pixel(page, group, content);
            if got.iter().zip(expected).any(|(a, b)| a.abs_diff(*b) > 2) {
                wrong.push(format!("{group}: {content}: {got:?}, expected {expected:?}"));
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// Draws an image or stencil over the whole page.
fn image(name: &str) -> String {
    format!("20 0 0 20 0 0 cm /{name} Do")
}

/// The mask of a Type 3 glyph's image is opacity or shape as that of any other image, and the
/// transparent frame that the renderer puts around it is neither.
#[cfg_attr(target_arch = "wasm32", wasm_bindgen_test::wasm_bindgen_test)]
#[cfg_attr(not(target_arch = "wasm32"), test)]
fn an_image_in_a_glyph_has_the_shape_it_has_outside() {
    const BLUE: [u8; 3] = [0, 0, 255];
    let red = format!("1 0 0 rg {FULL}");
    let mut cases = vec![(format!("{red} {}", image("SoftFine")), [127, 127, 255])];
    // The colors where the soft mask is opacity, and where it is shape.
    for (glyph, opacity, shape) in
        [("a", [127, 127, 255], [127, 0, 128]), ("b", [127, 127, 255], [127, 0, 128]), ("c", BLUE, BLUE), ("e", RED, RED), ("f", RED, RED)]
    {
        let show = format!("BT /Glyphs 1 Tf ({glyph}) Tj ET");
        cases.push((format!("{red} {show}"), opacity));
        cases.push((format!("{red} /Shape gs {show}"), shape));
    }
    // An image covers every pixel that its edges touch, in a glyph as outside.
    for element in ["9.5 0 0 20 10.5 0 cm /Soft Do", "BT /Glyphs 1 Tf (d) Tj ET"] {
        cases.push((format!("{red} {element}"), [127, 127, 255]));
    }
    check("", &[ISOLATED, NON_ISOLATED], &cases);
}

/// Text in the font `/Shapes` that shows `glyph`.
fn shape(glyph: &str) -> String {
    format!("BT /Shapes 1 Tf ({glyph}) Tj ET")
}

/// A stencil in an uncolored glyph has the opacity and the soft mask of the text. Both are opacity or
/// shape as for a stencil outside a glyph, which each case is compared with.
#[cfg_attr(target_arch = "wasm32", wasm_bindgen_test::wasm_bindgen_test)]
#[cfg_attr(not(target_arch = "wasm32"), test)]
fn a_stencil_in_a_glyph_has_the_shape_it_has_outside() {
    const BLUE: [u8; 3] = [0, 0, 255];
    let red = format!("1 0 0 rg {FULL}");
    let mut cases = vec![];
    for paint in ["0 0 1 rg", "/Pattern cs /Blue scn", "/Pattern cs /Cover scn"] {
        // The colors where the alpha is opacity, and where it is shape.
        for (states, opacity, shaped) in [
            ("", BLUE, BLUE),
            ("/Half gs", [127, 127, 255], [127, 0, 128]),
            ("/Masked gs", [127, 127, 255], [127, 0, 128]),
            ("/Half gs /Masked gs", [191, 191, 255], [191, 0, 64]),
            ("/Clear gs", WHITE, RED),
        ] {
            for element in [shape("g"), shape("k"), image("Stencil")] {
                cases.push((format!("{red} {paint} {states} {element}"), opacity));
                cases.push((format!("{red} {paint} {states} /Shape gs {element}"), shaped));
            }
            // It covers nothing here.
            cases.push((format!("{red} {paint} {states} {}", shape("h")), RED));
        }
    }
    check("", &[ISOLATED, NON_ISOLATED], &cases);
    // The element blends with the initial backdrop of the group, which is the white page or nothing.
    for (group, blended) in [(ISOLATED, BLUE), (NON_ISOLATED, [255, 255, 0])] {
        let cases = [shape("g"), image("Stencil")].map(|element| (format!("{red} 0 0 1 rg /Difference gs {element}"), blended));
        check(&format!("1 g {FULL}"), &[group], &cases);
    }
}

/// The soft mask of the text applies to all that an uncolored glyph draws, also outside a knockout group.
#[cfg_attr(target_arch = "wasm32", wasm_bindgen_test::wasm_bindgen_test)]
#[cfg_attr(not(target_arch = "wasm32"), test)]
fn an_uncolored_glyph_is_drawn_through_the_soft_mask() {
    let mut wrong = vec![];
    for (glyph, state, expected) in [
        ("g", "", [127, 0, 128]),
        // The group in the glyph covers half of the pixel.
        ("i", "", [191, 0, 64]),
        ("j", "", [127, 0, 128]),
        ("j", "/Shape gs", [127, 0, 128]),
        // Once for the whole group, as the opacity.
        ("k", "", [127, 0, 128]),
        ("k", "/Half gs", [191, 0, 64]),
        // Blue and white differ by yellow, which the mask puts over the white page.
        ("g", "1 g 0 0 20 20 re f 0 0 1 rg /Difference gs", [255, 255, 127]),
    ] {
        let page = format!("1 0 0 rg {FULL} 0 0 1 rg 0 0 1 RG {state} /Masked gs {}", shape(glyph));
        let got = pixel(&page, ISOLATED, "");
        if got.iter().zip(&expected).any(|(a, b)| a.abs_diff(*b) > 2) {
            wrong.push(format!("{glyph} {state}: {got:?}, expected {expected:?}"));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[cfg_attr(target_arch = "wasm32", wasm_bindgen_test::wasm_bindgen_test)]
#[cfg_attr(not(target_arch = "wasm32"), test)]
fn partial_coverage_applies_once() {
    let red = format!("1 0 0 rg {FULL}");
    check(
        "",
        &[ISOLATED, NON_ISOLATED],
        &[
            // 0.498 red + 0.502 blue: a path, and a group whose content is that path.
            (format!("{red} 0 0 1 rg {EDGE}"), [127, 0, 128]),
            (format!("{red} /Edge Do"), [127, 0, 128]),
            // 0.498 of 0.498 red + 0.502 green, and 0.502 blue.
            (format!("{red} /Inner Do"), [63, 64, 128]),
            // 0.498 red + 0.502 x (0.502 blue over the white page).
            (format!("{red} /Half gs {}", image("Keyed")), [191, 64, 128]),
            (format!("{red} /Half gs /Pattern cs /Blue scn {EDGE}"), [191, 64, 128]),
            (format!("{red} /Half gs /Edge Do"), [191, 64, 128]),
        ],
    );
}

#[cfg_attr(target_arch = "wasm32", wasm_bindgen_test::wasm_bindgen_test)]
#[cfg_attr(not(target_arch = "wasm32"), test)]
fn alpha_that_is_opacity_does_not_hold_back_the_knockout() {
    let red = format!("1 0 0 rg {FULL}");
    // Shape 1 and opacity 0.502: none of the red, 0.502 blue over the white page.
    let expected = [127, 127, 255];
    let cases = [
        format!("/Half gs 0 0 1 rg {FULL}"),
        format!("/Masked gs 0 0 1 rg {FULL}"),
        format!("/Masked gs /Pattern cs /Blue scn {FULL}"),
        format!("/Half gs 0 0 1 rg {}", image("Stencil")),
        format!("/Masked gs 0 0 1 rg {}", image("Stencil")),
        format!("/Half gs /Pattern cs /Blue scn {}", image("Stencil")),
        image("Soft"),
        "/Faded Do".to_owned(),
    ];
    check("", &[ISOLATED, NON_ISOLATED], &cases.map(|element| (format!("{red} {element}"), expected)));
}

#[cfg_attr(target_arch = "wasm32", wasm_bindgen_test::wasm_bindgen_test)]
#[cfg_attr(not(target_arch = "wasm32"), test)]
fn alpha_that_is_shape_keeps_what_it_does_not_replace() {
    let red = format!("1 0 0 rg {FULL} /Shape gs");
    // Shape 0.502 and opacity 1: 0.498 red + 0.502 blue.
    let expected = [127, 0, 128];
    let mut cases = [
        format!("/Half gs 0 0 1 rg {FULL}"),
        format!("/Masked gs 0 0 1 rg {FULL}"),
        format!("/Half gs /Pattern cs /Blue scn {FULL}"),
        format!("/Half gs 0 0 1 rg {}", image("Stencil")),
        format!("/Masked gs 0 0 1 rg {}", image("Stencil")),
        image("Soft"),
        "/Half gs q 20 0 0 20 0 0 cm /Soft Do Q".to_owned(),
        "/Faded Do".to_owned(),
    ]
    .map(|element| (format!("{red} {element}"), expected))
    .to_vec();
    // The opacity of the image and its mask: shape 0.252. The same for a group at half opacity whose
    // content sets a half again: 0.748 red + 0.252 blue.
    cases[6].1 = [191, 0, 64];
    cases.push((format!("{red} /Half gs /Faded Do"), [191, 0, 64]));
    check("", &[ISOLATED, NON_ISOLATED], &cases);
}

#[cfg_attr(target_arch = "wasm32", wasm_bindgen_test::wasm_bindgen_test)]
#[cfg_attr(not(target_arch = "wasm32"), test)]
fn elements_of_several_blend_modes_blend_with_the_backdrop_alone() {
    let magenta = format!("1 0 1 rg {FULL}");
    check(
        &magenta,
        &[NON_ISOLATED],
        &[
            // White in Difference mode over magenta is green: 0.498 green + 0.502 blue.
            (format!("/Difference gs 1 g {FULL} /Normal gs 0 0 1 rg {EDGE}"), [0, 127, 128]),
            // 0.498 blue + 0.502 green.
            (format!("0 0 1 rg {FULL} /Difference gs 1 g {EDGE}"), [0, 128, 127]),
            // 0.498 green + 0.502 x (0.498 magenta + 0.502 blue).
            (format!("/Difference gs 1 g {FULL} /Normal gs /Half gs 0 0 1 rg {EDGE}"), [64, 127, 128]),
            // Blue in Difference mode over magenta is red: 0.498 green + 0.502 red.
            (format!("0 1 0 rg {FULL} /Difference gs /Edge Do"), [128, 127, 0]),
            // With alpha as shape: 0.498 blue + 0.502 green.
            (format!("0 0 1 rg {FULL} /Difference gs /Shape gs /Half gs 1 g {FULL}"), [0, 128, 127]),
        ],
    );
}

/// The colors that [`pixel_within`] gives as the budget grows, without repeats.
fn steps(page: &str, group: &str, content: &str) -> Vec<[u8; 3]> {
    let mut seen = vec![];
    for max_coverage in (200..4_000).step_by(20) {
        let color = pixel_within(Some(max_coverage), page, group, content);
        if seen.last() != Some(&color) {
            seen.push(color);
        }
    }
    seen
}

#[cfg_attr(target_arch = "wasm32", wasm_bindgen_test::wasm_bindgen_test)]
#[cfg_attr(not(target_arch = "wasm32"), test)]
fn a_render_budget_never_leaves_a_group_cleared_and_not_drawn() {
    // First the white page fits, then the red and then the group that replaces it.
    let red = format!("1 0 0 rg {FULL}");
    assert_eq!(steps("", ISOLATED, &format!("{red} /Faded Do")), [[0; 3], WHITE, RED, [127, 127, 255]]);
    // A group that is drawn on canvases of its own.
    let whole = pixel("", ISOLATED, &format!("{red} /Cmyk Do"));
    assert_eq!(steps("", ISOLATED, &format!("{red} /Cmyk Do")), [[0; 3], WHITE, RED, whole]);
}

#[cfg_attr(target_arch = "wasm32", wasm_bindgen_test::wasm_bindgen_test)]
#[cfg_attr(not(target_arch = "wasm32"), test)]
fn a_render_budget_never_leaves_an_element_with_a_blend_mode_cleared_and_not_drawn() {
    // The white page, the magenta one, blue, and white in Difference mode over the magenta.
    let (magenta, blue) = (format!("1 0 1 rg {FULL}"), format!("0 0 1 rg {FULL}"));
    let expected = [[0; 3], WHITE, [255, 0, 255], [0, 0, 255], [0, 255, 0]];
    assert_eq!(steps(&magenta, NON_ISOLATED, &format!("{blue} /Difference gs 1 g {FULL}")), expected);
}

/// The shape of a tiling pattern is that of what its cell draws (ISO 32000-2 §8.7.3 and §11.4.6): what
/// is under a gap stays, and what is under a paint at half opacity goes.
#[cfg_attr(target_arch = "wasm32", wasm_bindgen_test::wasm_bindgen_test)]
#[cfg_attr(not(target_arch = "wasm32"), test)]
fn a_tiling_pattern_replaces_what_is_under_the_shape_of_its_cell() {
    let red = format!("1 0 0 rg {FULL}");
    let fill = |pattern: &str, path: &str| format!("{red} /Pattern cs /{pattern} scn {path}");
    let stencil = image("Stencil");
    let mut cases = vec![
        (fill("Gaps", FULL), RED),
        (fill("Gaps", &stencil), RED),
        (format!("{red} /Pattern CS /Gaps SCN 20 w 0 10 m 20 10 l S"), RED),
        (fill("Cover", FULL), [0, 0, 255]),
        // The cell covers half of the pixel, and then the path does: 0.498 red + 0.502 blue.
        (fill("Border", FULL), [127, 0, 128]),
        (fill("Cover", EDGE), [127, 0, 128]),
        // Alpha as shape: the same.
        (format!("{red} /Shape gs /Half gs /Pattern cs /Cover scn {FULL}"), [127, 0, 128]),
        (format!("{red} /Shape gs /Masked gs /Pattern cs /Cover scn {FULL}"), [127, 0, 128]),
    ];
    // 0.502 blue over the white page.
    let faded = [127, 127, 255];
    for pattern in ["Thin", "Once"] {
        cases.push((fill(pattern, FULL), faded));
        cases.push((fill(pattern, &stencil), faded));
        // 0.498 red + 0.502 x (0.502 blue over the white page).
        cases.push((fill(pattern, EDGE), [191, 64, 128]));
        // The half of the graphics state is shape, and that of the cell is not: the same.
        cases.push((format!("{red} /Shape gs /Half gs /Pattern cs /{pattern} scn {FULL}"), [191, 64, 128]));
    }
    for state in ["Half", "Masked"] {
        cases.push((format!("{red} /{state} gs /Pattern cs /Cover scn {FULL}"), faded));
        // 0.252 blue over the white page.
        cases.push((format!("{red} /{state} gs /Pattern cs /Thin scn {FULL}"), [191, 191, 255]));
    }
    check("", &[ISOLATED, NON_ISOLATED], &cases);
}

/// White in Difference mode over the magenta page is green, and what is under a gap stays.
#[cfg_attr(target_arch = "wasm32", wasm_bindgen_test::wasm_bindgen_test)]
#[cfg_attr(not(target_arch = "wasm32"), test)]
fn a_tiling_pattern_blends_with_the_backdrop_alone() {
    let content = |pattern: &str| format!("0 1 0 rg {FULL} /Difference gs /Pattern cs /{pattern} scn {FULL}");
    // Blue in Difference mode over magenta is red.
    let cases = [(content("Gaps"), [0, 255, 0]), (content("Cover"), RED)];
    check(&format!("1 0 1 rg {FULL}"), &[NON_ISOLATED], &cases);
}

/// First the white page fits the budget, then the red and then the pattern, whose color and shape are
/// two draws.
#[cfg_attr(target_arch = "wasm32", wasm_bindgen_test::wasm_bindgen_test)]
#[cfg_attr(not(target_arch = "wasm32"), test)]
fn a_render_budget_leaves_out_a_tiling_pattern_together_with_its_shape() {
    let content = format!("1 0 0 rg {FULL} /Pattern cs /Thin scn {FULL}");
    assert_eq!(steps("", ISOLATED, &content), [[0; 3], WHITE, RED, [127, 127, 255]]);
}

/// `/SMaskInData` selects an opacity that the data may not have: the color key applies then, which is
/// shape. The opacity that the data has is a soft mask.
#[cfg_attr(target_arch = "wasm32", wasm_bindgen_test::wasm_bindgen_test)]
#[cfg_attr(not(target_arch = "wasm32"), test)]
fn the_alpha_of_a_jpeg_2000_image_is_what_decoding_it_finds() {
    let red = format!("1 0 0 rg {FULL}");
    let cases = [
        (format!("{red} {}", image("JpxKeyed")), RED),
        // 0.502 of the gray 128 over the white page.
        (format!("{red} {}", image("JpxSoft")), [191; 3]),
        // 0.498 red + 0.502 of the gray 128.
        (format!("{red} /Shape gs {}", image("JpxSoft")), [191, 64, 64]),
    ];
    check("", &[ISOLATED, NON_ISOLATED], &cases);
}

/// The group blends in CMYK on canvases of its own, and its shape is still that of its content.
#[cfg_attr(target_arch = "wasm32", wasm_bindgen_test::wasm_bindgen_test)]
#[cfg_attr(not(target_arch = "wasm32"), test)]
fn a_cmyk_group_replaces_what_is_under_its_shape() {
    let alone = pixel("", ISOLATED, "/Cmyk Do");
    assert!(alone[0] < 200 && alone[2] > 200, "cyan at half opacity: {alone:?}");
    let red = format!("1 0 0 rg {FULL}");
    // Where the content covers half of the pixel: 0.498 red and 0.502 of the group alone.
    let half = |red: u8, group: u8| (f64::from(red) * 0.498 + f64::from(group) * 0.502).round() as u8;
    let edge = [half(255, alone[0]), half(0, alone[1]), half(0, alone[2])];
    let cases = [(format!("{red} /Cmyk Do"), alone), (format!("{red} /CmykEdge Do"), edge)];
    check("", &[ISOLATED, NON_ISOLATED], &cases);
}
