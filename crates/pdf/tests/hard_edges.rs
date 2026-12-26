//! Hard edges and supersampling (`Options::hard_edges`, `raster::render_supersampled_into`):
//! black shapes that share an edge on a white page leave no grey seam.
#![cfg(feature = "raster")]
use craft_pdf::{
    open_slice,
    raster::{self, Error, Options, RenderCache},
};

/// A white-backed render of a one-page PDF `width` × `height` points drawing `content`, at one
/// pixel per point; `factor` 0 is a plain render, any other a supersampled one.
fn render(width: u32, height: u32, content: &str, options: Options, factor: u32) -> Result<Vec<u8>, Error> {
    render_with(width, height, content, "", &[], options, factor)
}

/// [`render`] with page `resources` and stream `objects`, numbered from 5, each its dictionary
/// entries and its data.
fn render_with(
    width: u32,
    height: u32,
    content: &str,
    resources: &str,
    objects: &[(&str, &str)],
    options: Options,
    factor: u32,
) -> Result<Vec<u8>, Error> {
    let extra: String = objects
        .iter()
        .enumerate()
        .map(|(i, (dict, data))| format!("{} 0 obj << {dict} /Length {} >> stream\n{data}\nendstream endobj\n", i + 5, data.len()))
        .collect();
    let bytes = format!(
        "%PDF-1.7\n1 0 obj << /Type /Catalog /Pages 2 0 R >> endobj\n\
         2 0 obj << /Type /Pages /Kids [3 0 R] /Count 1 >> endobj\n\
         3 0 obj << /Type /Page /Parent 2 0 R /MediaBox [0 0 {width} {height}] /Resources << {resources} >> /Contents 4 0 R >> endobj\n\
         4 0 obj << /Length {} >> stream\n{content}\nendstream endobj\n{extra}\
         trailer << /Root 1 0 R >>\n%%EOF",
        content.len()
    );
    let pdf = open_slice(bytes.as_bytes(), None).unwrap();
    let page = &pdf.pages()[0];
    let options = Options { background: [255; 4], ..options };
    let mut buffer = vec![0u8; (width * height * 4) as usize];
    let cache = RenderCache::new();
    if factor == 0 {
        raster::render_into(page, &cache, &Default::default(), &options, &mut buffer)?;
    } else {
        raster::render_supersampled_into(page, &cache, &Default::default(), &options, factor, &mut buffer)?;
    }
    Ok(buffer)
}

/// The lightest red value among pixels `xs` × `ys` of a `width`-pixel-wide raster: 0 where every
/// one is black.
fn lightest(rgba: &[u8], width: u32, xs: std::ops::Range<u32>, ys: std::ops::Range<u32>) -> u8 {
    ys.flat_map(|y| xs.clone().map(move |x| ((y * width + x) * 4) as usize)).map(|i| rgba[i]).max().unwrap()
}

/// Two black boxes on a 20 × 4 page meeting at `x`.
fn join(x: f32) -> String {
    format!("0 0 {x} 4 re f {x} 0 {} 4 re f", 20.0 - x)
}

/// A black square from 2 to 18 on a 20 × 20 page, filled as its two halves either side of the
/// diagonal.
const DIAGONAL: &str = "2 2 m 18 2 l 18 18 l h f 2 2 m 18 18 l 2 18 l h f";

#[cfg_attr(not(target_arch = "wasm32"), test)]
#[cfg_attr(target_arch = "wasm32", wasm_bindgen_test::wasm_bindgen_test)]
fn default_rendering_antialiases_and_shows_the_join() {
    // The case the option exists for, pinned so a change of default shows: anti-aliased edges
    // are partial, and two of them composited in turn let the white page through.
    let edge = render(20, 4, "0 0 10.5 4 re f", Options::default(), 0).unwrap();
    assert!((64..192).contains(&edge[10 * 4]), "a half-covered pixel is grey: {}", edge[10 * 4]);
    for x in [10.3, 10.5] {
        let page = render(20, 4, &join(x), Options::default(), 0).unwrap();
        assert!(lightest(&page, 20, 0..20, 0..4) > 32, "join at {x}");
    }
    let page = render(20, 20, DIAGONAL, Options::default(), 0).unwrap();
    assert!(lightest(&page, 20, 2..18, 2..18) > 32);
}

#[cfg_attr(not(target_arch = "wasm32"), test)]
#[cfg_attr(target_arch = "wasm32", wasm_bindgen_test::wasm_bindgen_test)]
fn hard_edges_leave_no_join() {
    let hard = Options { hard_edges: true, ..Default::default() };
    for x in [10.0, 10.3, 10.5] {
        let page = render(20, 4, &join(x), hard, 0).unwrap();
        assert_eq!(lightest(&page, 20, 0..20, 0..4), 0, "join at {x}");
    }
    let page = render(20, 20, DIAGONAL, hard, 0).unwrap();
    assert_eq!(lightest(&page, 20, 2..18, 2..18), 0);
}

#[cfg_attr(not(target_arch = "wasm32"), test)]
#[cfg_attr(target_arch = "wasm32", wasm_bindgen_test::wasm_bindgen_test)]
fn a_supersampled_render_is_smooth_with_no_join() {
    for x in [10.3, 10.5] {
        let page = render(20, 4, &join(x), Options::default(), 4).unwrap();
        assert!(lightest(&page, 20, 0..20, 0..4) <= 8, "join at {x}");
    }
    let page = render(20, 20, DIAGONAL, Options::default(), 4).unwrap();
    assert!(lightest(&page, 20, 2..18, 2..18) <= 8);
    // A lone edge partway across a pixel still comes out partial, not stepped.
    let edge = render(20, 4, "0 0 10.5 4 re f", Options::default(), 4).unwrap();
    assert!((64..192).contains(&edge[10 * 4]), "a half-covered pixel is grey: {}", edge[10 * 4]);
}

#[cfg_attr(not(target_arch = "wasm32"), test)]
#[cfg_attr(target_arch = "wasm32", wasm_bindgen_test::wasm_bindgen_test)]
fn a_supersampled_hairline_stays_one_output_pixel_wide() {
    // A zero-width line is drawn at the thinnest-stroke floor; measured in fine pixels it would
    // shrink to a quarter of an output pixel and print light grey.
    let page = render(20, 4, "0 w 10.5 0 m 10.5 4 l S", Options::default(), 4).unwrap();
    assert!(page[10 * 4] < 64, "hairline pixel: {}", page[10 * 4]);
}

#[cfg_attr(not(target_arch = "wasm32"), test)]
#[cfg_attr(target_arch = "wasm32", wasm_bindgen_test::wasm_bindgen_test)]
fn a_fine_raster_past_the_limit_is_refused() {
    let side = raster::MAX_SIDE / 2;
    assert_eq!(render(side, 1, "", Options::default(), 4), Err(Error::OutputLimit));
    assert_eq!(render(4, 1, "", Options::default(), raster::MAX_SUPERSAMPLE + 1), Err(Error::InvalidOptions));
}

fn hard() -> Options {
    Options { hard_edges: true, ..Default::default() }
}

#[cfg_attr(not(target_arch = "wasm32"), test)]
#[cfg_attr(target_arch = "wasm32", wasm_bindgen_test::wasm_bindgen_test)]
fn a_tiling_pattern_cell_is_drawn_with_hard_edges() {
    // The cell is drawn by a renderer of its own, which must take the page's edges.
    let join = join(10.3);
    let pattern = ("/PatternType 1 /PaintType 1 /TilingType 1 /BBox [0 0 20 4] /XStep 20 /YStep 4 /Resources << >>", join.as_str());
    let page = render_with(20, 4, "/Pattern cs /P0 scn 0 0 20 4 re f", "/Pattern << /P0 5 0 R >>", &[pattern], hard(), 0).unwrap();
    assert_eq!(lightest(&page, 20, 0..20, 0..4), 0);
}

#[cfg_attr(not(target_arch = "wasm32"), test)]
#[cfg_attr(target_arch = "wasm32", wasm_bindgen_test::wasm_bindgen_test)]
fn shapes_drawn_after_an_image_keep_hard_edges() {
    // The image path sets a threshold of its own for the image, then must put back the page's.
    let image = "q 1 0 0 1 0 0 cm BI /W 1 /H 1 /CS /G /BPC 8 /F /AHx ID 00> EI Q ";
    let page = render(20, 4, &format!("{image}{}", join(10.3)), hard(), 0).unwrap();
    assert_eq!(lightest(&page, 20, 0..20, 0..4), 0);
}

#[cfg_attr(not(target_arch = "wasm32"), test)]
#[cfg_attr(target_arch = "wasm32", wasm_bindgen_test::wasm_bindgen_test)]
fn an_isolated_cmyk_group_is_drawn_with_hard_edges() {
    // An isolated group blending in DeviceCMYK is drawn as ink passes, each by a renderer of its
    // own. Its black converts through the CMYK profile, so the join must match the inside.
    let content = format!("0 0 0 1 k {}", join(10.3));
    let group =
        ("/Type /XObject /Subtype /Form /BBox [0 0 20 4] /Group << /S /Transparency /CS /DeviceCMYK /I true >> /Resources << >>", content.as_str());
    let page = render_with(20, 4, "/X0 Do", "/XObject << /X0 5 0 R >>", &[group], hard(), 0).unwrap();
    let inside = page[2 * 4];
    assert!(inside < 128, "the group is drawn: {inside}");
    assert_eq!(lightest(&page, 20, 0..20, 0..4), inside);
}

#[cfg_attr(not(target_arch = "wasm32"), test)]
#[cfg_attr(target_arch = "wasm32", wasm_bindgen_test::wasm_bindgen_test)]
fn a_hairline_on_a_pixel_boundary_doubles_with_hard_edges() {
    // A `0 w` line at x = 10 is widened to the one-pixel floor, 9.5 to 10.5: half of pixels 9 and
    // 10, and the threshold counts both as covered. Supersampling keeps one pixel of ink.
    let ink = |page: Vec<u8>| (0..20).map(|x| 255 - u32::from(page[x * 4])).sum::<u32>();
    let stepped = ink(render(20, 4, "0 w 10 0 m 10 4 l S", hard(), 0).unwrap());
    assert_eq!(stepped, 2 * 255, "two whole pixels");
    let smooth = ink(render(20, 4, "0 w 10 0 m 10 4 l S", Options::default(), 4).unwrap());
    assert!((192..320).contains(&smooth), "about one pixel: {smooth}");
}

#[cfg_attr(not(target_arch = "wasm32"), test)]
#[cfg_attr(target_arch = "wasm32", wasm_bindgen_test::wasm_bindgen_test)]
fn a_shared_diagonal_leaves_no_seam_at_any_subpixel_offset() {
    // Two triangles share a diagonal of slope `rise / 16`, moved by a fraction of a pixel. Each
    // pixel on the diagonal is split between them, and somewhere along it the two parts are
    // within rounding of a half each; one of them must still draw it.
    // This pins rounding to nearest (it fails with a cutoff of 129); the cutoff's margin for
    // float error at an exact half is argued at `Edges::HARD_THRESHOLD`, not tested.
    let hard = Options { hard_edges: true, ..Default::default() };
    for rise in [16.0, 13.0, 8.0, 7.0, 3.0] {
        for i in 0..8 {
            for j in 0..8 {
                let (dx, dy) = (0.05 + i as f32 * 0.117, 0.05 + j as f32 * 0.113);
                let content = format!("1 0 0 1 {dx} {dy} cm 2 2 m 18 2 l 18 {top} l h f 2 2 m 18 {top} l 18 18 l 2 18 l h f", top = 2.0 + rise);
                let page = render(20, 20, &content, hard, 0).unwrap();
                assert_eq!(lightest(&page, 20, 3..17, 3..17), 0, "rise {rise}, offset ({dx}, {dy})");
            }
        }
    }
}

#[cfg_attr(not(target_arch = "wasm32"), test)]
#[cfg_attr(target_arch = "wasm32", wasm_bindgen_test::wasm_bindgen_test)]
fn a_square_split_on_its_diagonal_leaves_no_seam_at_a_fractional_corner() {
    // A corner at 1.5603 puts the diagonal through pixel corners, so pixels on it are split in
    // exactly two halves, each within float error of half.
    let c = 1.5603_f32;
    let content = format!("{c} {c} m {e} {c} l {e} {e} l h f {c} {c} m {e} {e} l {c} {e} l h f", e = c + 16.0);
    let page = render(20, 20, &content, hard(), 0).unwrap();
    assert_eq!(lightest(&page, 20, 3..17, 3..17), 0);
    let page = render(20, 20, &content, Options::default(), 4).unwrap();
    assert!(lightest(&page, 20, 3..17, 3..17) <= 8);
}

/// Four black boxes on a 20 × 20 page, one in each quadrant around (`x`, `y`).
fn junction(x: f32, y: f32) -> String {
    format!("0 0 {x} {y} re f {x} 0 {} {y} re f 0 {y} {x} {} re f {x} {y} {} {} re f", 20.0 - x, 20.0 - y, 20.0 - x, 20.0 - y)
}

#[cfg_attr(not(target_arch = "wasm32"), test)]
#[cfg_attr(target_arch = "wasm32", wasm_bindgen_test::wasm_bindgen_test)]
fn four_shapes_meeting_at_a_pixel_centre_leave_a_hole_with_hard_edges() {
    // A known limit: each box covers a quarter of the pixel the four share, below the threshold,
    // so none draws it. Any junction of three or more shapes can do this at factor 1.
    let page = render(20, 20, &junction(10.5, 10.5), Options::default(), 1).unwrap();
    assert_eq!(page[(9 * 20 + 10) * 4], 255, "the shared pixel is left white");
    assert_eq!(lightest(&page, 20, 0..20, 0..9), 0);
    assert_eq!(lightest(&page, 20, 0..20, 10..20), 0);
}

#[cfg_attr(not(target_arch = "wasm32"), test)]
#[cfg_attr(target_arch = "wasm32", wasm_bindgen_test::wasm_bindgen_test)]
fn a_supersampled_render_bounds_a_junction_hole_to_one_fine_pixel() {
    // For this fixture, four boxes, the hole is one fine pixel, a sixteenth of the output pixel at
    // factor 4. Swept over junction positions a sixteenth of a pixel apart, the lightest pixel
    // anywhere is at most that sixteenth (16 of 255), and a hole does show. Other shapes are not
    // bounded by this.
    let mut worst = 0;
    for i in 0..16 {
        for j in 0..16 {
            let (x, y) = (10.0 + i as f32 / 16.0, 10.0 + j as f32 / 16.0);
            let page = render(20, 20, &junction(x, y), Options::default(), 4).unwrap();
            worst = worst.max(lightest(&page, 20, 0..20, 0..20));
        }
    }
    assert!((1..=16).contains(&worst), "worst junction pixel: {worst}");
}

/// Draws a 20 × 4 page black through a soft mask of type `kind` whose group draws `group`.
fn through_mask(kind: &str, group: &str, factor: u32) -> Vec<u8> {
    let form = ("/Type /XObject /Subtype /Form /BBox [0 0 20 4] /Group << /S /Transparency /CS /DeviceRGB >> /Resources << >>", group);
    let resources = format!("/ExtGState << /G0 << /SMask << /Type /Mask /S /{kind} /G 5 0 R >> >> >>");
    render_with(20, 4, "/G0 gs 0 g 0 0 20 4 re f", &resources, &[form], Options::default(), factor).unwrap()
}

#[cfg_attr(not(target_arch = "wasm32"), test)]
#[cfg_attr(target_arch = "wasm32", wasm_bindgen_test::wasm_bindgen_test)]
fn a_supersampled_hairline_in_a_soft_mask_matches_one_on_the_page() {
    // The mask is drawn at the fine resolution too, so its thinnest-stroke floor must be one
    // output pixel as on the page, not one fine pixel.
    let line = "0 w 10.5 0 m 10.5 4 l S";
    let ink = |page: &[u8]| (0..20).map(|x| 255 - u32::from(page[x * 4])).sum::<u32>();
    let on_page = ink(&render(20, 4, line, Options::default(), 4).unwrap());
    let luminosity = ink(&through_mask("Luminosity", &format!("1 G {line}"), 4));
    let alpha = ink(&through_mask("Alpha", &format!("0 G {line}"), 4));
    for (kind, masked) in [("luminosity", luminosity), ("alpha", alpha)] {
        assert!(masked.abs_diff(on_page) <= 16, "{kind} mask: {masked}, page: {on_page}");
    }
}

#[cfg_attr(not(target_arch = "wasm32"), test)]
#[cfg_attr(target_arch = "wasm32", wasm_bindgen_test::wasm_bindgen_test)]
fn a_slanted_image_keeps_hard_edges() {
    let image = "/Type /XObject /Subtype /Image /Width 1 /Height 1 /ColorSpace /DeviceGray /BitsPerComponent 8";
    let options = Options { hard_edges: true, ..Default::default() };
    let content = "q 80 -8 8 80 6 14 cm /I Do Q";
    let drawn = render_with(100, 100, content, "/XObject << /I 5 0 R >>", &[(image, "\0")], options, 0).unwrap();
    assert!(drawn.contains(&0), "the image is drawn");
    assert!(drawn.iter().all(|v| [0, 255].contains(v)), "a pixel is covered in part");
}
