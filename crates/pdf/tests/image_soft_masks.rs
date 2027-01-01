#![cfg(all(feature = "raster", feature = "test-support"))]
#![allow(clippy::unwrap_used)]

//! Which masks of an image replace the soft mask of the graphics state, and which are drawn through
//! it (ISO 32000-1 §11.6.4.3 and Table 89).

use craft_pdf::{
    interpret::{
        BlendMode, ClipPath, Context, Device, GlyphDrawMode, Image, InterpreterCache, InterpreterSettings, Paint, PathDrawMode, RasterImage,
        SoftMask, TransformExt, font::Glyph,
    },
    open_slice,
    raster::{self, Options, RenderCache},
    testing::Pdf,
};
use kurbo::{Affine, BezPath, Rect};

const WHITE: [u8; 3] = [255; 3];
const GREEN: [u8; 3] = [0, 255, 0];
/// The keys of a form that is a knockout group, and of one that is also isolated.
const KNOCKOUT: Option<&str> = Some("/Group << /S /Transparency /K true >>");
const ISOLATED_KNOCKOUT: Option<&str> = Some("/Group << /S /Transparency /K true /I true >>");

/// A 2 × 2 image, red on the top row and blue on the bottom one, with `keys` in its dictionary.
/// Object 7 is a stencil mask and object 8 a soft mask, both of which hide the bottom row.
fn two_rows(keys: &str) -> (String, Vec<u8>) {
    (format!("/Width 2 /Height 2 /BitsPerComponent 8 {keys}"), [[255, 0, 0], [255, 0, 0], [0, 0, 255], [0, 0, 255]].concat())
}

/// A 1 × 1 JPEG 2000 image of `components` 8-bit components, with `keys` in its dictionary. Its
/// packets are empty, so every sample is the midpoint, 128. A fourth component is its opacity.
fn jpeg_2000(components: u8, keys: &str) -> (String, Vec<u8>) {
    let mut data = vec![0xff, 0x4f, 0xff, 0x51, 0, 38 + 3 * components, 0, 0]; // SOC, SIZ.
    // The image and tile areas: size, offset, tile size, tile offset.
    for value in [1_u32, 1, 0, 0, 1, 1, 0, 0] {
        data.extend(value.to_be_bytes());
    }
    data.extend([0, components]);
    for _ in 0..components {
        data.extend([7, 1, 1]); // Eight bits, no subsampling.
    }
    data.extend([0xff, 0x52, 0, 12, 0, 0, 0, 1, 0, 0, 4, 4, 0, 1]); // COD: no decomposition levels.
    data.extend([0xff, 0x5c, 0, 4, 0x40, 0x40]); // QCD: no quantization.
    data.extend([0xff, 0x90, 0, 10, 0, 0, 0, 0, 0, 14 + components, 0, 1, 0xff, 0x93]); // SOT, SOD.
    data.extend(std::iter::repeat_n(0, usize::from(components))); // An empty packet for each.
    data.extend([0xff, 0xd9]); // EOC.
    (format!("/Width 1 /Height 1 /Filter /JPXDecode {keys}"), data)
}

/// A 1 × 1 JPEG 2000 image whose data can't be read, with `keys` in its dictionary.
fn damaged(keys: &str) -> (String, Vec<u8>) {
    let (keys, mut data) = jpeg_2000(3, keys);
    data.truncate(20); // In the middle of SIZ.
    (keys, data)
}

/// `image` with its JPEG 2000 data in hexadecimal digits, which a filter before `JPXDecode` reads.
fn in_hex((keys, data): (String, Vec<u8>)) -> (String, Vec<u8>) {
    let keys = keys.replace("/Filter /JPXDecode", "/Filter [/ASCIIHexDecode /JPXDecode]");
    (keys, (data.iter().map(|byte| format!("{byte:02x}")).collect::<String>() + ">").into_bytes())
}

/// The RGB in the middle of the top left, top right, bottom left and bottom right of a 40 × 40 pt
/// page over white that runs `before` and draws `image` over all of it: on the page, or inside a
/// form with the keys `form`. `/Masked gs` sets a soft mask of 50 % on the left half and nothing on
/// the right, `/Half gs` a fill opacity of 50 %, `/Shape gs` that alpha is shape, and `/Multiply gs`
/// that blend mode. `/Red sh` paints a red shading, `/Boxed sh` the same one inside a `/BBox` of the
/// page's size, and `/Mesh sh` a red triangle over the bottom left half; `/Red` is also a pattern.
/// `/In Do` draws `image` through `/Masked gs` in a transparency group of its own.
fn draw(before: &str, image: &(String, Vec<u8>), form: Option<&str>) -> [[u8; 3]; 4] {
    draw_within(None, before, image, form).0
}

/// [`draw`] with the render budget `max_coverage`, and whether it left something out.
fn draw_within(max_coverage: Option<usize>, before: &str, image: &(String, Vec<u8>), form: Option<&str>) -> ([[u8; 3]; 4], bool) {
    let pdf = open_slice(&page(before, image, form), None).unwrap();
    let options = Options { background: [255; 4], max_coverage, ..Default::default() };
    let page = raster::render(&pdf.pages()[0], &RenderCache::new(), &Default::default(), &options).unwrap();
    let corners = [(10, 10), (30, 10), (10, 30), (30, 30)].map(|(x, y)| page.bytes()[(y * 40 + x) * 4..][..3].try_into().unwrap());
    (corners, page.diagnostics.content_truncated)
}

/// The file that `draw` renders.
fn page(before: &str, (keys, data): &(String, Vec<u8>), form: Option<&str>) -> Vec<u8> {
    let content = format!("{before} q 40 0 0 40 0 0 cm /Im Do Q");
    let masked = "/Masked << /SMask << /S /Luminosity /G 5 0 R >> >>";
    let states = format!("/ExtGState << {masked} /Half << /ca 0.5 >> /Shape << /AIS true >> /Multiply << /BM /Multiply >> >>");
    let red = "/FunctionType 2 /Domain [0 1] /C0 [1 0 0] /C1 [1 0 0] /N 1";
    let shading = format!("/Red << /ShadingType 2 /ColorSpace /DeviceRGB /Coords [0 0 40 0] /Extend [true true] /Function << {red} >> >>");
    let boxed = shading.replace("/Red <<", "/Boxed << /BBox [0 0 40 40]");
    let pattern = shading.replace("/Red <<", "/Red << /PatternType 2 /Shading <<") + " >>";
    let paints = format!("/Shading << {shading} {boxed} /Mesh 11 0 R >> /Pattern << {pattern} >>");
    let resources = format!("/Resources << {states} {paints} /XObject << /Im 6 0 R /Fm 9 0 R /In 10 0 R >> >>");
    let mesh = "/ShadingType 4 /ColorSpace /DeviceRGB /BitsPerCoordinate 8 /BitsPerComponent 8 /BitsPerFlag 8 /Decode [0 40 0 40 0 1 0 1 0 1]";
    Pdf::new()
        .obj("<< /Type /Catalog /Pages 2 0 R >>")
        .obj("<< /Type /Pages /Kids [3 0 R] /Count 1 >>")
        .obj(format!("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 40 40] /Contents 4 0 R {resources} >>"))
        .stream("", if form.is_some() { "/Fm Do" } else { &content })
        .stream("/Type /XObject /Subtype /Form /BBox [0 0 40 40] /Group << /S /Transparency /CS /DeviceGray >>", ".5 g 0 0 20 40 re f")
        .stream(&format!("/Type /XObject /Subtype /Image /ColorSpace /DeviceRGB {keys}"), data)
        .stream("/Type /XObject /Subtype /Image /Width 2 /Height 2 /ImageMask true /BitsPerComponent 1", [0x00, 0xc0])
        .stream("/Type /XObject /Subtype /Image /Width 2 /Height 2 /ColorSpace /DeviceGray /BitsPerComponent 8", [255, 255, 0, 0])
        .stream(&format!("/Type /XObject /Subtype /Form /BBox [0 0 40 40] {resources} {}", form.unwrap_or_default()), &content)
        .stream(
            &format!("/Type /XObject /Subtype /Form /BBox [0 0 40 40] {resources} /Group << /S /Transparency >>"),
            "/Masked gs 40 0 0 40 0 0 cm /Im Do",
        )
        .stream(mesh, [[0, 0, 0, 255, 0, 0], [0, 255, 0, 255, 0, 0], [0, 0, 255, 255, 0, 0]].concat())
        .build()
}

/// A device in a knockout group that has only the older hook, and counts its calls.
struct OlderHook(usize);

impl<'a> Device<'a> for OlderHook {
    fn set_soft_mask(&mut self, _: Option<SoftMask<'a>>) {}
    fn set_blend_mode(&mut self, _: BlendMode) {}
    fn draw_path(&mut self, _: &BezPath, _: Affine, _: &Paint<'a>, _: &PathDrawMode) {}
    fn push_clip_path(&mut self, _: &ClipPath) {}
    fn push_transparency_group(&mut self, _: f32, _: Option<SoftMask<'a>>, _: BlendMode) {}
    fn draw_glyph(&mut self, _: &Glyph<'a>, _: Affine, _: Affine, _: &Paint<'a>, _: &GlyphDrawMode) {}
    fn draw_image(&mut self, _: Image<'a, '_>, _: Affine) {}
    fn pop_clip_path(&mut self) {}
    fn pop_transparency_group(&mut self) {}
    fn in_knockout_group(&mut self) -> bool {
        true
    }
    fn knockout_image(&mut self, _: &RasterImage<'_>, _: Affine) {
        self.0 += 1;
    }
}

#[cfg_attr(target_arch = "wasm32", wasm_bindgen_test::wasm_bindgen_test)]
#[cfg_attr(not(target_arch = "wasm32"), test)]
fn a_device_with_only_the_older_knockout_hook_gets_the_unmasked_images() {
    let cases = [
        (two_rows(""), 1),
        (two_rows("/Mask [0 0 0 0 255 255]"), 0),
        (two_rows("/Mask 7 0 R"), 0),
        (two_rows("/SMask 8 0 R"), 0),
        // Its data has no opacity to select, so it is unmasked.
        (jpeg_2000(3, "/SMaskInData 1"), 1),
        (jpeg_2000(3, "/SMaskInData 1 /Mask [0 0 0 0 0 0]"), 0),
        (jpeg_2000(4, "/SMaskInData 1"), 0),
        (damaged("/SMaskInData 1"), 0),
    ];
    for (image, calls) in cases {
        assert_eq!(older_hook_calls(&image), calls, "{}", image.0);
    }
}

/// How many times [`OlderHook`] is called for a page that draws `image` through a soft mask.
fn older_hook_calls(image: &(String, Vec<u8>)) -> usize {
    let pdf = open_slice(&page("/Masked gs", image, None), None).unwrap();
    let page = &pdf.pages()[0];
    let cache = InterpreterCache::new();
    let area = Rect::new(0.0, 0.0, 40.0, 40.0);
    let mut context = Context::new(page.initial_transform(true).to_kurbo(), area, &cache, page.xref(), InterpreterSettings::default());
    let mut device = OlderHook(0);
    craft_pdf::interpret_page(page, &mut context, &mut device).unwrap();
    device.0
}

/// An image whose dictionary gives more pixels than the limit, 2^28, isn't drawn. Its data isn't
/// read for an opacity then, not through the filters before `JPXDecode` either. The data here has
/// no opacity, so reading it would make this an unmasked image, which the device is told of.
#[cfg_attr(target_arch = "wasm32", wasm_bindgen_test::wasm_bindgen_test)]
#[cfg_attr(not(target_arch = "wasm32"), test)]
fn an_image_past_the_pixel_limit_is_not_read_for_its_opacity() {
    let (keys, data) = in_hex(jpeg_2000(3, "/SMaskInData 1"));
    for (width, calls) in [(1, 1), (1 << 28, 1), ((1 << 28) + 1, 0), (u32::MAX, 0)] {
        let image = (keys.replace("/Width 1 ", &format!("/Width {width} ")), data.clone());
        assert_eq!(older_hook_calls(&image), calls, "{}", image.0);
    }
}

#[cfg_attr(target_arch = "wasm32", wasm_bindgen_test::wasm_bindgen_test)]
#[cfg_attr(not(target_arch = "wasm32"), test)]
fn a_color_keyed_image_is_drawn_through_the_soft_mask() {
    let keyed = two_rows("/Mask [0 0 0 0 255 255]"); // Leaves out blue.
    for form in [None, Some("")] {
        let [faded, ..] = draw("/Masked gs", &two_rows(""), form);
        let [red, _, keyed_out, _] = draw("", &keyed, form);
        assert!(faded != red && faded != WHITE && keyed_out == WHITE, "{form:?}");
        assert_eq!(draw("/Masked gs", &keyed, form), [faded, WHITE, WHITE, WHITE], "{form:?}");
    }
}

#[cfg_attr(target_arch = "wasm32", wasm_bindgen_test::wasm_bindgen_test)]
#[cfg_attr(not(target_arch = "wasm32"), test)]
fn a_color_keyed_image_preserves_artwork_under_its_transparent_row() {
    let keyed = two_rows("/Mask [0 0 0 0 255 255]");
    let red = [255, 0, 0];
    assert_eq!(draw("0 1 0 rg 0 0 40 40 re f", &keyed, KNOCKOUT), [red, red, GREEN, GREEN]);
}

#[cfg_attr(target_arch = "wasm32", wasm_bindgen_test::wasm_bindgen_test)]
#[cfg_attr(not(target_arch = "wasm32"), test)]
fn a_faded_color_keyed_image_knocks_out_what_is_under_its_other_colors() {
    let keyed = two_rows("/Mask [0 0 0 0 255 255]");
    let [masked, ..] = draw("/Masked gs", &keyed, None);
    let [half, ..] = draw("/Half gs", &keyed, None);
    for form in [KNOCKOUT, ISOLATED_KNOCKOUT] {
        // Where the soft mask hides the image, its shape still removes the green.
        assert_eq!(draw("0 1 0 rg 0 0 40 40 re f /Masked gs", &keyed, form), [masked, WHITE, GREEN, GREEN], "{form:?}");
        assert_eq!(draw("0 1 0 rg 0 0 40 40 re f /Half gs", &keyed, form), [half, half, GREEN, GREEN], "{form:?}");
        // In a group of its own. The clip leaves out the image that is drawn after it.
        let nested = "0 1 0 rg 0 0 40 40 re f /In Do 50 50 1 1 re W n";
        assert_eq!(draw(nested, &keyed, form), [masked, WHITE, GREEN, GREEN], "{form:?}");
    }
}

#[cfg_attr(target_arch = "wasm32", wasm_bindgen_test::wasm_bindgen_test)]
#[cfg_attr(not(target_arch = "wasm32"), test)]
fn a_render_budget_leaves_out_the_clear_with_the_image_or_shading() {
    let green = "0 1 0 rg 0 0 40 40 re f";
    let cases = [
        (two_rows("/Mask [0 0 0 0 255 255]"), format!("{green} /Half gs")),
        (two_rows(""), format!("{green} /Half gs")),
        // The clip leaves out the image that is drawn after the shading.
        (two_rows(""), format!("{green} /Red sh 50 50 1 1 re W n")),
    ];
    for (image, before) in cases {
        let whole = draw(&before, &image, KNOCKOUT);
        assert!(whole[0] != GREEN && whole[0] != WHITE, "{before}");
        // As the budget grows, first the white page fits, then the green and then what replaces it.
        let mut seen = vec![];
        for max_coverage in (3_000..8_000).step_by(20) {
            let (corners, truncated) = draw_within(Some(max_coverage), &before, &image, KNOCKOUT);
            assert!(truncated || corners == whole, "{before} {max_coverage}");
            if seen.last() != Some(&corners) {
                seen.push(corners);
            }
        }
        assert_eq!(seen, [[[0; 3]; 4], [WHITE; 4], [GREEN; 4], whole], "{}{before}", image.0);
    }
}

#[cfg_attr(target_arch = "wasm32", wasm_bindgen_test::wasm_bindgen_test)]
#[cfg_attr(not(target_arch = "wasm32"), test)]
fn a_render_budget_counts_whole_tiles_on_a_canvas_smaller_than_one() {
    let image = two_rows("");
    let pdf = open_slice(&page("0 1 0 rg 0 0 40 40 re f /Half gs", &image, KNOCKOUT), None).unwrap();
    let pixel = |max_coverage| -> [u8; 4] {
        let options = Options { scale: [1.0 / 40.0; 2], size: Some([1, 1]), background: [255; 4], max_coverage, ..Default::default() };
        let page = raster::render(&pdf.pages()[0], &RenderCache::new(), &Default::default(), &options).unwrap();
        page.bytes().try_into().unwrap()
    };
    let (white, green, whole) = ([255; 4], [0, 255, 0, 255], pixel(None));
    assert!(whole != white && whole != green);
    // The green is never cleared without the image that replaces it, which would show the white page.
    let mut seen = vec![];
    for max_coverage in 1..200 {
        let pixel = pixel(Some(max_coverage));
        if seen.last() != Some(&pixel) {
            seen.push(pixel);
        }
    }
    assert_eq!(seen, [[0; 4], white, green, whole]);
}

#[cfg_attr(target_arch = "wasm32", wasm_bindgen_test::wasm_bindgen_test)]
#[cfg_attr(not(target_arch = "wasm32"), test)]
fn a_render_budget_counts_a_stroke_whose_miter_alone_is_on_the_page() {
    // The tip reaches from the corner at x = 49 to about x = 13. The clip leaves out the image.
    let before = "0 1 0 rg 0 0 40 40 re f /Pattern CS /Red SCN 8 w 79 6.1 m 49 9.5 l 79 12.9 l S 50 50 1 1 re W n";
    let mut seen = vec![];
    for max_coverage in (3_000..8_000).step_by(20) {
        let ([.., corner], _) = draw_within(Some(max_coverage), before, &two_rows(""), KNOCKOUT);
        if seen.last() != Some(&corner) {
            seen.push(corner);
        }
    }
    assert_eq!(seen, [[0; 3], WHITE, GREEN, [255, 0, 0]]);
}

#[cfg_attr(target_arch = "wasm32", wasm_bindgen_test::wasm_bindgen_test)]
#[cfg_attr(not(target_arch = "wasm32"), test)]
fn a_shading_that_paints_nothing_does_not_end_a_render_budget() {
    let image = two_rows("");
    // The clip leaves out the image that is drawn last.
    let clip = "50 50 1 1 re W n";
    let on_page = ["/Mesh sh", "/Boxed sh", "/Pattern cs /Red scn 0 0 40 40 re f"];
    for shading in on_page {
        assert_eq!(draw(&format!("{shading} {clip}"), &image, KNOCKOUT)[2], [255, 0, 0], "{shading}");
    }
    let off_page = ["q 1 0 0 1 60 0 cm /Mesh sh Q", "q 1 0 0 1 60 0 cm /Boxed sh Q", "/Pattern cs /Red scn 60 0 10 10 re f"];
    let green = format!("0 1 0 rg 0 0 40 40 re f {clip}");
    for shading in off_page {
        let before = format!("{shading} {green}");
        let mut painted = 0;
        for max_coverage in (3_000..8_000).step_by(20) {
            let (corners, _) = draw_within(Some(max_coverage), &before, &image, KNOCKOUT);
            assert_eq!(corners, draw_within(Some(max_coverage), &green, &image, KNOCKOUT).0, "{shading} {max_coverage}");
            painted += usize::from(corners == [GREEN; 4]);
        }
        assert!((1..250).contains(&painted), "{shading}: the green fits some of the 250 budgets, not all");
    }
}

#[cfg_attr(target_arch = "wasm32", wasm_bindgen_test::wasm_bindgen_test)]
#[cfg_attr(not(target_arch = "wasm32"), test)]
fn a_shading_or_image_outside_the_clip_does_not_end_a_render_budget() {
    let corner = "0 0 40 8 re 32 0 8 40 re W n";
    let clipped_out = [
        "50 50 1 1 re W n /Red sh".to_owned(),
        "50 50 1 1 re W n /Mesh sh".to_owned(),
        "50 50 1 1 re W n /Pattern CS /Red SCN 8 w 0 20 m 40 20 l S".to_owned(),
        "0 0 40 8 re W n /Pattern cs /Red scn 0 20 40 20 re f".to_owned(),
        // Inside the bounds of the clip, in the part that it leaves out.
        format!("{corner} /Pattern cs /Red scn 4 20 12 12 re f"),
        format!("{corner} /Pattern CS /Red SCN 4 w 4 24 m 20 24 l S"),
        format!("{corner} /Half gs 12 0 0 12 4 20 cm /Im Do"),
    ];
    // The clip leaves out the image that is drawn last.
    let green = "0 1 0 rg 0 0 40 40 re f 50 50 1 1 re W n";
    for image in [two_rows(""), two_rows("/Mask [0 0 0 0 255 255]")] {
        for paint in &clipped_out {
            let before = format!("q {paint} Q {green}");
            let mut painted = 0;
            for max_coverage in (3_000..8_000).step_by(20) {
                let (corners, _) = draw_within(Some(max_coverage), &before, &image, KNOCKOUT);
                assert_eq!(corners, draw_within(Some(max_coverage), green, &image, KNOCKOUT).0, "{paint} {max_coverage}");
                painted += usize::from(corners == [GREEN; 4]);
            }
            assert!((1..250).contains(&painted), "{paint}: the green fits some of the 250 budgets, not all");
        }
    }
}

#[cfg_attr(target_arch = "wasm32", wasm_bindgen_test::wasm_bindgen_test)]
#[cfg_attr(not(target_arch = "wasm32"), test)]
fn opacity_in_the_data_replaces_the_masks_of_jpeg_2000_images_only() {
    let green = "0 1 0 rg 0 0 40 40 re f /Half gs";
    for mask in ["/Mask [0 0 0 0 255 255]", "/SMask 8 0 R", "/Mask 7 0 R"] {
        let (image, plain) = (two_rows(&format!("/SMaskInData 1 {mask}")), two_rows(mask));
        let own = draw("", &plain, None);
        assert!(own[0] != WHITE && own[3] == WHITE, "{mask}");
        assert_eq!(draw("", &image, None), own, "{mask}");
        assert_eq!(draw(green, &image, KNOCKOUT), draw(green, &plain, KNOCKOUT), "{mask}");
    }
    // The key would leave out every sample.
    let image = jpeg_2000(4, "/SMaskInData 1 /Mask [128 128 128 128 128 128]");
    assert_eq!(draw("", &image, None), draw("", &jpeg_2000(4, "/SMaskInData 1"), None));
}

#[cfg_attr(target_arch = "wasm32", wasm_bindgen_test::wasm_bindgen_test)]
#[cfg_attr(not(target_arch = "wasm32"), test)]
fn a_soft_mask_that_is_opacity_does_not_hold_back_the_knockout() {
    let image = jpeg_2000(3, "/SMaskInData 0");
    let expected = draw("/Masked gs", &image, None);
    assert!(expected[0] != WHITE && expected[1] == WHITE);
    for form in [KNOCKOUT, ISOLATED_KNOCKOUT] {
        assert_eq!(draw("0 1 0 rg 0 0 40 40 re f /Masked gs", &image, form), expected, "{form:?}");
        // The path that is drawn last has the soft mask too.
        let path_through_mask = "0 1 0 rg 0 0 40 40 re f /Masked gs 0 0 1 1 re f";
        assert_eq!(draw(path_through_mask, &image, form), expected, "{form:?}");
    }
}

#[cfg_attr(target_arch = "wasm32", wasm_bindgen_test::wasm_bindgen_test)]
#[cfg_attr(not(target_arch = "wasm32"), test)]
fn a_soft_mask_that_is_shape_keeps_what_is_under_its_hidden_part() {
    let keyed = two_rows("/Mask [0 0 0 0 255 255]");
    for image in [jpeg_2000(3, "/SMaskInData 0"), two_rows(""), keyed] {
        let over_green = "0 1 0 rg 0 0 40 40 re f /Shape gs /Masked gs";
        // All alpha is shape, so the image replaces as much of the green as it paints.
        let expected = draw(over_green, &image, None);
        assert!(expected[0] != GREEN && expected[1] == GREEN && expected[3] == GREEN, "{}", image.0);
        for form in [KNOCKOUT, ISOLATED_KNOCKOUT] {
            assert_eq!(draw(over_green, &image, form), expected, "{} {form:?}", image.0);
            // Both are multiplied with the white page, and not with each other.
            let multiplied = "/Multiply gs 0 1 0 rg 0 0 40 40 re f /Shape gs /Masked gs";
            assert_eq!(draw(multiplied, &image, form), expected, "{} {form:?}", image.0);
            for before in ["0 1 0 rg 0 0 40 40 re f /Shape gs /Multiply gs /Masked gs", "0 1 0 rg 0 0 40 40 re f /Shape gs /In Do 50 50 1 1 re W n"] {
                let [covered, right, _, bottom_right] = draw(before, &image, form);
                assert_ne!(covered, GREEN, "{before} {} {form:?}", image.0);
                assert_eq!([right, bottom_right], [GREEN; 2], "{before} {} {form:?}", image.0);
            }
        }
    }
}

#[cfg_attr(target_arch = "wasm32", wasm_bindgen_test::wasm_bindgen_test)]
#[cfg_attr(not(target_arch = "wasm32"), test)]
fn the_soft_mask_or_stencil_mask_of_an_image_replaces_the_soft_mask() {
    // An `/SMask` also replaces a color key beside it, which would leave out red.
    for keys in ["/SMask 8 0 R", "/Mask 7 0 R", "/SMask 8 0 R /Mask [255 255 0 0 0 0]"] {
        let image = two_rows(keys);
        let own = draw("", &image, None);
        assert!(own[0] != WHITE && own[3] == WHITE, "{keys}");
        assert_eq!(draw("/Masked gs", &image, None), own, "{keys}");
    }
}

#[cfg_attr(target_arch = "wasm32", wasm_bindgen_test::wasm_bindgen_test)]
#[cfg_attr(not(target_arch = "wasm32"), test)]
fn only_opacity_selected_in_the_data_replaces_the_soft_mask() {
    let masked = draw("/Masked gs", &jpeg_2000(3, ""), None);
    assert!(masked[0] != WHITE && masked[1] == WHITE);
    assert_eq!(draw("/Masked gs", &jpeg_2000(3, "/SMaskInData 0"), None), masked);
    // The key has no meaning for data that is not JPEG 2000.
    assert_eq!(draw("/Masked gs", &two_rows("/SMaskInData 1"), None), draw("/Masked gs", &two_rows(""), None));

    let own = draw("", &jpeg_2000(4, "/SMaskInData 1"), None);
    let opaque = draw("", &jpeg_2000(4, "/SMaskInData 0"), None);
    assert!(own[1] != WHITE && own[1] != opaque[1], "the opacity in the data applies");
    for keys in ["/SMaskInData 1", "/SMaskInData 2"] {
        let image = jpeg_2000(4, keys);
        assert_eq!(draw("/Masked gs", &image, None), draw("", &image, None), "{keys}");
    }
}

/// `/SMaskInData` selects nothing in data without an opacity. The image then has the masks that its
/// other keys give it, and only an `/SMask` or a stencil `/Mask` replaces the soft mask.
#[cfg_attr(target_arch = "wasm32", wasm_bindgen_test::wasm_bindgen_test)]
#[cfg_attr(not(target_arch = "wasm32"), test)]
fn an_image_keeps_the_soft_mask_when_its_data_has_no_opacity_to_select() {
    let masked = draw("/Masked gs", &jpeg_2000(3, ""), None);
    assert!(masked[0] != WHITE && masked[1] == WHITE);
    // Every sample is 128: the first key leaves out nothing and the second one all of the image.
    let keeps = [("", masked), ("/Mask [0 0 0 0 0 0]", masked), ("/Mask [128 128 128 128 128 128]", [WHITE; 4])];
    for selected in ["/SMaskInData 1", "/SMaskInData 2"] {
        for (mask, expected) in keeps {
            let image = jpeg_2000(3, &format!("{selected} {mask}"));
            for form in [None, Some(""), KNOCKOUT, ISOLATED_KNOCKOUT] {
                assert_eq!(draw("/Masked gs", &image, form), expected, "{} {form:?}", image.0);
                // In a group of its own. The clip leaves out the image that is drawn after it.
                assert_eq!(draw("/In Do 50 50 1 1 re W n", &image, form), expected, "{} {form:?}", image.0);
            }
            assert_eq!(draw("/Masked gs", &in_hex(image), None), expected, "{selected} {mask}");
        }
        for mask in ["/SMask 8 0 R", "/Mask 7 0 R"] {
            let image = jpeg_2000(3, &format!("{selected} {mask}"));
            let own = draw("", &image, None);
            assert!(own[0] != WHITE && own[3] == WHITE, "{}", image.0);
            assert_eq!(draw("/Masked gs", &image, None), own, "{}", image.0);
        }
        // The opacity that the data does have replaces the soft mask behind another filter too.
        let own = in_hex(jpeg_2000(4, selected));
        assert_eq!(draw("/Masked gs", &own, None), draw("", &jpeg_2000(4, selected), None), "{selected}");
        assert_eq!(draw("/Masked gs", &damaged(selected), None), [WHITE; 4], "{selected}");
    }
}

#[cfg_attr(target_arch = "wasm32", wasm_bindgen_test::wasm_bindgen_test)]
#[cfg_attr(not(target_arch = "wasm32"), test)]
fn an_image_without_a_mask_in_effect_knocks_out_what_is_under_it() {
    let over_black = "0 g 0 0 40 40 re f /Half gs";
    let knockout = Some("/Group << /S /Transparency /K true >>");
    let cases = [
        (jpeg_2000(4, ""), jpeg_2000(4, "/SMaskInData 0")),
        (two_rows(""), two_rows("/SMaskInData 1")),
        // A null entry is an absent one.
        (two_rows(""), two_rows("/SMask null /Mask null")),
    ];
    for (plain, image) in cases {
        let expected = draw(over_black, &plain, knockout);
        assert_ne!(expected, draw(over_black, &plain, None));
        assert_eq!(draw(over_black, &image, knockout), expected, "{}", image.0);
    }
}
