//! Tests of one page, or a rectangle of it, as SVG.

use super::{Error, Options, page_to_svg, size};
use crate::open_slice;

/// The bytes of a one-page PDF.
struct Doc(Vec<u8>);

impl Doc {
    fn convert(&self, region: Option<[f32; 4]>) -> Result<String, Error> {
        let pdf = open_slice(&self.0, None).expect("a PDF");
        let page = pdf.pages().first().expect("a page");
        page_to_svg(page, &Default::default(), &Options { region, ..Default::default() })
    }

    fn svg(&self) -> Result<String, Error> {
        self.convert(None)
    }

    fn region(&self, r: [f32; 4]) -> Result<String, Error> {
        self.convert(Some(r))
    }

    /// [`size::estimate`] of the page, uncapped.
    fn size(&self) -> u64 {
        let pdf = open_slice(&self.0, None).expect("a PDF");
        let page = pdf.pages().first().expect("a page");
        let (w, h) = page.render_dimensions();
        size::estimate(page, w, h, &Default::default(), u64::MAX)
    }
}

/// A one-page document with the page attributes `page` (boxes, rotation), the content stream
/// `content` and Helvetica as `/F1`.
fn svg_page(page: &str, content: &str) -> Doc {
    let pdf = format!(
        "%PDF-1.7
1 0 obj << /Type /Catalog /Pages 2 0 R >> endobj
2 0 obj << /Type /Pages /Kids [3 0 R] /Count 1 >> endobj
3 0 obj << /Type /Page /Parent 2 0 R {page} /Contents 4 0 R /Resources << /Font << /F1 5 0 R >> >> >> endobj
4 0 obj << /Length {} >> stream
{content}
endstream endobj
5 0 obj << /Type /Font /Subtype /Type1 /BaseFont /Helvetica >> endobj
trailer << /Root 1 0 R >>
%%EOF",
        content.len()
    );
    Doc(pdf.into_bytes())
}

#[test]
fn svg_export_sizes_the_page_from_its_crop_box_and_rotation() {
    let svg = svg_page("/MediaBox [0 0 200 100]", "").svg().expect("an SVG");
    assert!(svg.starts_with("<svg viewBox=\"0 0 200 100\" width=\"200\" height=\"100\" "), "{svg}");
    assert!(svg.contains("xmlns=\"http://www.w3.org/2000/svg\"") && svg.contains("background-color: rgba(255, 255, 255, 255)"), "{svg}");
    let rotated = svg_page("/MediaBox [0 0 200 100] /Rotate 90", "").svg().expect("an SVG");
    assert!(rotated.starts_with("<svg viewBox=\"0 0 100 200\" width=\"100\" height=\"200\" "), "{rotated}");
    let cropped = svg_page("/MediaBox [0 0 200 100] /CropBox [10 10 110 60]", "").svg().expect("an SVG");
    assert!(cropped.starts_with("<svg viewBox=\"0 0 100 50\" width=\"100\" height=\"50\" "), "{cropped}");
}

#[test]
fn svg_export_draws_shapes_as_paths_and_text_as_outlines() {
    let svg = svg_page("/MediaBox [0 0 200 100]", "0 0 1 rg 10 10 30 20 re f BT /F1 12 Tf 20 70 Td (Hello) Tj ET").svg().expect("an SVG");
    assert!(svg.lines().any(|l| l.trim_start().starts_with("<path d=\"M") && l.contains("fill=\"#0000ff\"")), "the blue rectangle: {svg}");
    // Each glyph is a `<use>` of its outline path, never SVG text.
    assert!(svg.contains("<use ") && !svg.contains("<text"), "{svg}");
}

#[test]
fn svg_export_of_clipping_text_paints_no_glyphs() {
    // `7 Tr` text only shapes the clip of what follows it (the vendored hayro-svg patch).
    let svg = svg_page("/MediaBox [0 0 200 100]", "BT /F1 48 Tf 7 Tr 20 30 Td (Hi) Tj ET 0 0 1 rg 0 0 200 100 re f").svg().expect("an SVG");
    assert!(!svg.contains("<use "), "no glyph is painted: {svg}");
    assert!(svg.contains("fill=\"#0000ff\"") && svg.contains("clip-path=\"url(#"), "the fill is clipped by the text: {svg}");
}

/// A 200×100 page drawing `content`, with a tiling pattern `/P1` whose cell (its BBox from
/// 10,10) fills with the axial shading pattern `/S1`, `/S1` itself, a Type 3 font `/T3` whose
/// `a` is a filled square, `/GS1`, a luminosity soft mask that fills the page, `/GS2`, the
/// Multiply blend mode, and `/Im1`, a 100×50 image mask.
fn paint_page(content: &str) -> Doc {
    let stream = |dict: &str, data: &str| format!("<< {dict} /Length {} >> stream\n{data}\nendstream", data.len());
    let objects = [
        "<< /Type /Catalog /Pages 2 0 R >>".to_string(),
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_string(),
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 100] /Contents 4 0 R /Resources << /Pattern << /P1 5 0 R /S1 6 0 R >> \
         /Font << /T3 7 0 R >> /XObject << /Im1 10 0 R >>              /ExtGState << /GS1 << /SMask << /S /Luminosity /G 9 0 R >> >> /GS2 << /BM /Multiply >> >> >> >>"
            .to_string(),
        stream("", content),
        stream(
            "/PatternType 1 /PaintType 1 /TilingType 1 /BBox [10 10 30 30] /XStep 20 /YStep 20 /Resources << /Pattern << /S1 6 0 R >> >>",
            "/Pattern cs /S1 scn 10 10 20 20 re f",
        ),
        "<< /PatternType 2 /Shading << /ShadingType 2 /ColorSpace /DeviceRGB /Coords [0 0 30 0] \
         /Function << /FunctionType 2 /Domain [0 1] /C0 [1 0 0] /C1 [0 0 1] /N 1 >> >> >>"
            .to_string(),
        "<< /Type /Font /Subtype /Type3 /FontBBox [0 0 1000 1000] /FontMatrix [0.001 0 0 0.001 0 0] /CharProcs << /a 8 0 R >> \
         /Encoding << /Type /Encoding /Differences [97 /a] >> /FirstChar 97 /LastChar 97 /Widths [1000] >>"
            .to_string(),
        stream("", "1000 0 0 0 1000 1000 d1 0 0 1000 1000 re f"),
        stream("/Type /XObject /Subtype /Form /BBox [0 0 200 100] /Group << /S /Transparency /CS /DeviceRGB >>", "1 g 0 0 200 100 re f"),
        stream("/Type /XObject /Subtype /Image /ImageMask true /Width 100 /Height 50 /BitsPerComponent 1", &"\0".repeat(13 * 50)),
    ];
    let mut pdf = String::from("%PDF-1.7\n");
    for (i, o) in objects.iter().enumerate() {
        pdf += &format!("{} 0 obj {o} endobj\n", i + 1);
    }
    pdf += "trailer << /Root 1 0 R >>\n%%EOF";
    Doc(pdf.into_bytes())
}

#[test]
fn svg_export_defines_every_paint_a_tiling_cell_uses() {
    // The cell's shading is keyed by its box where the cell is drawn (the vendored hayro-svg
    // patch): registered elsewhere, the cell's fill named a definition that was never written.
    let svg = paint_page("/Pattern cs /P1 scn 0 0 200 100 re f").svg().expect("an SVG");
    let ids =
        |open: &str, close: char| -> Vec<String> { svg.split(open).skip(1).map(|s| s.split(close).next().unwrap_or_default().to_string()).collect() };
    let refs = [ids("url(#", ')'), ids("href=\"#", '"')].concat();
    assert!(refs.len() >= 3, "the page's pattern, the cell's shading pattern and its raster: {svg}");
    for id in refs {
        assert!(svg.contains(&format!("id=\"{id}\"")), "#{id} has no definition: {svg}");
    }
}

/// [`size::estimate`]'s figure for [`paint_page`] drawing `content`.
fn size(content: &str) -> u64 {
    paint_page(content).size()
}

#[test]
fn svg_size_counts_what_hayro_svg_writes_beyond_the_page_draws() {
    let square = 128 + 5 * 64; // `re f`: one element, its m, three l and the close
    // A shading fill adds its unclipped raster, 100 × 50 pixels of 4 bytes, once per box.
    let shaded = size("/Pattern cs /S1 scn 0 0 100 50 re f");
    assert!(shaded >= square + 128 + 100 * 50 * 4, "{shaded}");
    assert_eq!(size("/Pattern cs /S1 scn 0 0 100 50 re f 0 0 100 50 re f") - shaded, square);
    // A tiling cell is written once for each transform it is drawn under.
    let same = size("/Pattern cs /P1 scn 0 0 10 10 re f 20 0 10 10 re f 40 0 10 10 re f");
    let moved = size("/Pattern cs /P1 scn 0 0 10 10 re f 1 0 0 1 20 0 cm 0 0 10 10 re f 1 0 0 1 20 0 cm 0 0 10 10 re f");
    assert!(moved >= same + 2 * square, "{same} {moved}");
    // So is each Type 3 glyph, with its procedure, and each soft mask with its content.
    let (one, three) = (size("BT /T3 10 Tf (a) Tj ET"), size("BT /T3 10 Tf (aaa) Tj ET"));
    assert!(three >= one + 2 * (128 + square), "{one} {three}");
    let (plain, masked) = (size("0 0 10 10 re f"), size("/GS1 gs 0 0 10 10 re f"));
    assert!(masked >= plain + square, "{plain} {masked}");
    // A shading over a box 10 000 pt square would be a 400 MB raster: refused before it's made.
    let huge = paint_page("100 0 0 100 0 0 cm /Pattern cs /S1 scn 0 0 100 100 re f").svg();
    assert_eq!(huge, Err(Error::OutputLimit));
}

#[test]
fn svg_size_counts_groups_and_pixels_as_hayro_svg_writes_them() {
    let square = 128 + 5 * 64;
    // While a soft mask or a blend mode is set, hayro-svg wraps each draw in a group of its own.
    let masked = size("/GS1 gs 0 0 10 10 re f");
    assert_eq!(size("/GS1 gs 0 0 10 10 re f 0 0 10 10 re f") - masked, 128 + square);
    let blended = size("/GS2 gs 0 0 10 10 re f");
    assert_eq!(size("/GS2 gs 0 0 10 10 re f 0 0 10 10 re f") - blended, 128 + square);
    // An image is a PNG in base64: up to 6⅔ bytes a pixel, not 4.
    let plain = size("q 100 0 0 50 0 0 cm /Im1 Do Q");
    assert!(plain >= 128 + 100 * 50 * 7, "{plain}");
    // An image mask filled with a pattern adds that paint over its box, once, and each draw
    // adds the masked group and the box path it is drawn as.
    let shaded = size("q 100 0 0 50 0 0 cm /Pattern cs /S1 scn /Im1 Do Q");
    assert!(shaded >= plain + 128 + 100 * 50 * size::PIXEL_BYTES, "{plain} {shaded}");
    let twice = size("q 100 0 0 50 0 0 cm /Pattern cs /S1 scn /Im1 Do /Im1 Do Q");
    assert_eq!(twice - shaded, plain + 128 + square, "{plain} {shaded} {twice}");
}

/// hayro-svg writes an outline glyph's path once, into `<defs>`, for each glyph and glyph transform
/// (its place in the text run), and a `<use>` of it each time it is drawn, so a font with huge
/// glyph outlines can't slip past the size cap.
#[test]
fn svg_size_counts_each_outline_glyph_path_once() {
    let size = |content: &str| svg_page("/MediaBox [0 0 200 100]", content).size();
    let none = size("BT /F1 12 Tf ET");
    let once = size("BT /F1 12 Tf (O) Tj ET");
    // Drawn again, the glyph adds only its `<use>`: its path is already defined.
    let again = size("BT /F1 12 Tf (O) Tj ET BT /F1 12 Tf (O) Tj ET");
    // An O is two closed rings of curves: its path is well over eight segments.
    assert!(once - none >= (again - once) + 128 + 8 * 64, "{none} {once} {again}");
}

#[test]
fn svg_export_of_an_infinite_page_box_is_an_error() {
    // A box f32 can hold that /UserUnit takes past f32 range in points. (A box without area, or
    // one too wide to read, is no error: it is read as missing, and the page is US Letter.)
    let wide = format!("/MediaBox [0 0 3{} 100] /UserUnit 2", "0".repeat(38));
    let infinite = svg_page(&wide, "").svg();
    assert_eq!(infinite, Err(Error::InvalidPage));
}

/// A page drawing a form of a 70,000-segment path 100 times is about 450 MB of SVG text by
/// `SvgSize`'s estimate. That is an error, not a String that grows until memory runs out.
#[test]
fn svg_export_of_a_page_too_big_for_svg_is_an_error() {
    let path: String = (0..70_000).map(|i| format!("{} {} l ", i % 200, i % 97)).collect();
    let form = format!("0 0 m {path}S");
    let content = "/Fm0 Do\n".repeat(100);
    let pdf = format!(
        "%PDF-1.7
1 0 obj << /Type /Catalog /Pages 2 0 R >> endobj
2 0 obj << /Type /Pages /Kids [3 0 R] /Count 1 >> endobj
3 0 obj << /Type /Page /Parent 2 0 R /MediaBox [0 0 200 100] /Contents 4 0 R /Resources << /XObject << /Fm0 5 0 R >> >> >> endobj
4 0 obj << /Length {} >> stream
{content}
endstream endobj
5 0 obj << /Type /XObject /Subtype /Form /BBox [0 0 200 100] /Length {} >> stream
{form}
endstream endobj
trailer << /Root 1 0 R >>
%%EOF",
        content.len(),
        form.len()
    );
    assert_eq!(Doc(pdf.into_bytes()).svg(), Err(Error::OutputLimit));
}

/// A 200×100 page with a red square at 10,10–30,30 (view space: top-left origin, y down), a
/// green bar at 40,20–80,40 and a blue square at 150,70–170,90.
fn three_squares() -> Doc {
    svg_page("/MediaBox [0 0 200 100]", "1 0 0 rg 10 70 20 20 re f 0 1 0 rg 40 60 40 20 re f 0 0 1 rg 150 10 20 20 re f")
}

#[test]
fn svg_region_is_sized_in_points_and_clipped_to_the_area() {
    let svg = three_squares().region([0.0, 0.0, 60.0, 50.0]).expect("an SVG");
    assert!(svg.starts_with("<svg viewBox=\"0 0 60 50\" width=\"60pt\" height=\"50pt\" "), "sized in points: {svg}");
    assert!(svg.contains("<clipPath id=\"pdfcraft-region\">") && svg.contains("clip-path=\"url(#pdfcraft-region)\""), "clipped to the area: {svg}");
    assert!(svg.contains("fill=\"rgb(255,255,255)\""), "an opaque background a pasted copy keeps: {svg}");
    let svg = three_squares().region([100.5, 25.0, 190.0, 95.0]).expect("an SVG");
    assert!(svg.starts_with("<svg viewBox=\"100.5 25 89.5 70\" width=\"89.5pt\" height=\"70pt\" "), "{svg}");
}

#[test]
fn svg_region_leaves_out_what_lies_wholly_outside_and_keeps_what_crosses_it() {
    let svg = three_squares().region([0.0, 0.0, 60.0, 50.0]).expect("an SVG");
    assert!(svg.contains("fill=\"#ff0000\""), "the square inside: {svg}");
    assert!(svg.contains("fill=\"#00ff00\""), "the bar across the edge, uncut: {svg}");
    assert!(!svg.contains("fill=\"#0000ff\""), "the square outside: {svg}");
    // The whole page still draws all three.
    let page = three_squares().svg().expect("an SVG");
    assert!(["#ff0000", "#00ff00", "#0000ff"].iter().all(|c| page.contains(&format!("fill=\"{c}\""))), "{page}");
}

#[test]
fn svg_region_of_a_rotated_page_is_in_the_shown_page_rotated_once() {
    // /Rotate 90 shows the 200×300 page as 300×200. The red square at user 10,10–30,20 shows at
    // 10,10–20,30; the blue one at user 160,260–180,280 shows at 260,160–280,180.
    let r = svg_page("/MediaBox [0 0 200 300] /Rotate 90", "1 0 0 rg 10 10 20 10 re f 0 0 1 rg 160 260 20 20 re f");
    let near = r.region([0.0, 0.0, 50.0, 50.0]).expect("an SVG");
    assert!(near.contains("fill=\"#ff0000\"") && !near.contains("fill=\"#0000ff\""), "{near}");
    let far = r.region([250.0, 150.0, 300.0, 200.0]).expect("the far corner is on the page");
    assert!(far.contains("fill=\"#0000ff\"") && !far.contains("fill=\"#ff0000\""), "{far}");
    assert_eq!(r.region([0.0, 250.0, 50.0, 290.0]), Err(Error::RegionOffPage));
}

#[test]
fn svg_region_keeps_every_definition_a_kept_draw_names() {
    // The pattern cell and its shading are drawn in their own space (here near 0,0), which a
    // cull in page space would wrongly empty for an area far from the page's origin.
    let svg = paint_page("/Pattern cs /P1 scn 0 0 200 100 re f").region([120.0, 40.0, 180.0, 90.0]).expect("an SVG");
    let ids =
        |open: &str, close: char| -> Vec<String> { svg.split(open).skip(1).map(|s| s.split(close).next().unwrap_or_default().to_string()).collect() };
    let refs = [ids("url(#", ')'), ids("href=\"#", '"')].concat();
    assert!(refs.len() >= 4, "the region clip, the page's pattern, the cell's shading pattern and its raster: {svg}");
    for id in refs {
        assert!(svg.contains(&format!("id=\"{id}\"")), "#{id} has no definition: {svg}");
    }
}

#[test]
fn svg_region_of_a_bad_or_off_page_area_is_an_error() {
    let r = three_squares();
    for bad in [[f32::NAN, 0.0, 10.0, 10.0], [0.0, 0.0, f32::INFINITY, 10.0], [0.0, f32::NEG_INFINITY, 10.0, 10.0]] {
        assert_eq!(r.region(bad), Err(Error::InvalidRegion), "{bad:?}");
    }
    for bad in [[10.0, 10.0, 10.0, 20.0], [10.0, 10.0, 20.0, 10.0], [20.0, 10.0, 10.0, 20.0], [10.0, 20.0, 20.0, 10.0]] {
        assert_eq!(r.region(bad), Err(Error::InvalidRegion), "{bad:?}");
    }
    assert_eq!(r.region([210.0, 0.0, 300.0, 50.0]), Err(Error::RegionOffPage));
    assert_eq!(r.region([-50.0, -50.0, -10.0, -10.0]), Err(Error::RegionOffPage));
    // An area partly off the page is cut to the page.
    let cut = r.region([150.0, 50.0, 400.0, 400.0]).expect("an SVG");
    assert!(cut.starts_with("<svg viewBox=\"150 50 50 50\" width=\"50pt\" height=\"50pt\" "), "{cut}");
}
