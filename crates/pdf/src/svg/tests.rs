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
        size::estimate(page, w, h, &Default::default(), u64::MAX).expect("a size")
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
    assert!(svg.contains("xmlns=\"http://www.w3.org/2000/svg\"") && svg.contains("background-color: rgba(255, 255, 255, 1)"), "{svg}");
    let rotated = svg_page("/MediaBox [0 0 200 100] /Rotate 90", "").svg().expect("an SVG");
    assert!(rotated.starts_with("<svg viewBox=\"0 0 100 200\" width=\"100\" height=\"200\" "), "{rotated}");
    let cropped = svg_page("/MediaBox [0 0 200 100] /CropBox [10 10 110 60]", "").svg().expect("an SVG");
    assert!(cropped.starts_with("<svg viewBox=\"0 0 100 50\" width=\"100\" height=\"50\" "), "{cropped}");
}

#[test]
fn svg_export_draws_shapes_as_paths_and_text_as_outlines() {
    let svg = svg_page("/MediaBox [0 0 200 100]", "0 0 1 rg 10 10 30 20 re f BT /F1 12 Tf 20 70 Td (Hello) Tj ET").svg().expect("an SVG");
    assert!(svg.split('<').any(|l| l.starts_with("path d=\"M") && l.contains("fill=\"#0000ff\"")), "the blue rectangle: {svg}");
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
            "/PatternType 1 /PaintType 1 /TilingType 1 /BBox [10 10 30 30] /XStep 40 /YStep 50 /Resources << /Pattern << /S1 6 0 R >> >>",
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

/// The `transform="matrix(1 0 0 -1 0 100)"` every draw on these 100 pt pages carries, as the size counts it.
const FLIP: u64 = 40;

/// [`size::estimate`]'s figure for [`paint_page`] drawing `content`.
fn size(content: &str) -> u64 {
    paint_page(content).size()
}

#[test]
fn svg_size_counts_what_hayro_svg_writes_beyond_the_page_draws() {
    let square = 128 + 29 + FLIP; // `0 0 10 10 re f`: one element and its `M0,0 L10,0 L10,10 L0,10 Z`, two spare bytes a point
    // A shading fill adds its unclipped raster, 100 × 50 pixels of 4 bytes, once per box.
    let shaded = size("/Pattern cs /S1 scn 0 0 100 50 re f");
    assert!(shaded >= square + 128 + 100 * 50 * 4, "{shaded}");
    assert_eq!(size("/Pattern cs /S1 scn 0 0 100 50 re f 0 0 100 50 re f") - shaded, 128 + 31 + FLIP); // the 100 × 50 box is 31 bytes of path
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
    let square = 128 + 29 + FLIP; // `0 0 10 10 re f`: one element and its `M0,0 L10,0 L10,10 L0,10 Z`, two spare bytes a point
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
    // The image, the group, and its 100 × 50 box path (31 bytes) with the transform it carries.
    let extra = twice - shaded - (plain - size::DOCUMENT_BYTES + 128 + 128 + 31);
    assert!((1..=64).contains(&extra), "{plain} {shaded} {twice}");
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
    assert!(once - none >= (again - once) + 128 + 8 * 20, "{none} {once} {again}");
}

#[test]
fn svg_export_of_an_infinite_page_box_is_an_error() {
    // A box f32 can hold that /UserUnit takes past f32 range in points. (A box without area, or
    // one too wide to read, is no error: it is read as missing, and the page is US Letter.)
    let wide = format!("/MediaBox [0 0 3{} 100] /UserUnit 2", "0".repeat(38));
    let infinite = svg_page(&wide, "").svg();
    assert_eq!(infinite, Err(Error::InvalidPage));
}

/// A page drawing a form of a 70,000-segment path 1,000 times is about 600 MB of SVG text by
/// `SvgSize`'s estimate. That is an error, not a String that grows until memory runs out.
#[test]
fn svg_export_of_a_page_too_big_for_svg_is_an_error() {
    let path: String = (0..70_000).map(|i| format!("{} {} l ", i % 200, i % 97)).collect();
    let form = format!("0 0 m {path}S");
    let content = "/Fm0 Do\n".repeat(1000);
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

/// A document of `objects` (numbered from 1: the catalog, the pages, the page, its content, then
/// these as 5 up), the page's `/Resources` being `resources`.
fn pdf_of(resources: &str, content: &str, objects: &[String]) -> Doc {
    let mut pdf = format!(
        "%PDF-1.7\n1 0 obj << /Type /Catalog /Pages 2 0 R >> endobj\n2 0 obj << /Type /Pages /Kids [3 0 R] /Count 1 >> endobj\n\
         3 0 obj << /Type /Page /Parent 2 0 R /MediaBox [0 0 200 100] /Contents 4 0 R /Resources << {resources} >> >> endobj\n\
         4 0 obj << /Length {} >> stream\n{content}\nendstream endobj\n",
        content.len()
    );
    for (i, o) in objects.iter().enumerate() {
        pdf += &format!("{} 0 obj {o} endobj\n", i + 5);
    }
    pdf += "trailer << /Root 1 0 R >>\n%%EOF";
    Doc(pdf.into_bytes())
}

fn stream(dict: &str, data: &str) -> String {
    format!("<< {dict} /Length {} >> stream\n{data}\nendstream", data.len())
}

const HELVETICA: &str = "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>";
const AXIAL: &str = "<< /PatternType 2 /Shading << /ShadingType 2 /ColorSpace /DeviceRGB /Coords [0 0 30 0] \
    /Function << /FunctionType 2 /Domain [0 1] /C0 [1 0 0] /C1 [0 0 1] /N 1 >> >> >>";

#[test]
fn svg_size_covers_a_cancelling_caller_and_the_coordinates_it_counts() {
    let doc = svg_page("/MediaBox [0 0 200 100]", &"0 0 10 10 re f ".repeat(50));
    let pdf = open_slice(&doc.0, None).expect("a PDF");
    let page = pdf.pages().first().expect("a page");
    let (w, h) = page.render_dimensions();
    let cancelled = crate::interpret::InterpreterSettings {
        cancelled: Some(std::sync::Arc::new(std::sync::atomic::AtomicBool::new(true))),
        ..Default::default()
    };
    assert_eq!(size::estimate(page, w, h, &cancelled, u64::MAX), Ok(0), "a caller who has cancelled gets no counting pass");
    // The writing pass then stops at once, so a cancelled call is never refused as too big.
    let options = Options { max_bytes: 1, ..Default::default() };
    assert!(page_to_svg(page, &cancelled, &options).is_ok());
    // Coordinates written in full, 100 cubic segments of 22-digit numbers: at least as big as the SVG.
    let curves: String = (0..100).map(|i| format!("{i}23456789012345678901 1123456789012345678901 2123456789012345678901 3123456789012345678901 4123456789012345678901 5123456789012345678901 c ")).collect();
    let doc = svg_page("/MediaBox [0 0 200 100]", &format!("0 0 m {curves}S"));
    assert!(doc.size() >= doc.svg().expect("an SVG").len() as u64, "{} {}", doc.size(), doc.svg().expect("an SVG").len());
}

#[test]
fn svg_size_counts_dash_arrays_and_alpha_images() {
    let dashes = "1 ".repeat(256);
    let dashed = svg_page("/MediaBox [0 0 200 100]", &format!("[{dashes}] 0 d 0 0 m 1 1 l S"));
    let solid = svg_page("/MediaBox [0 0 200 100]", "0 0 m 1 1 l S");
    // The 256 dash entries are 511 bytes of the SVG, and are counted.
    assert!(dashed.size() >= solid.size() + 511, "{} {}", dashed.size(), solid.size());
    // A 1×1 image with a 64×64 soft mask: the mask is a PNG of its own.
    let image = |mask: bool| {
        let objects = [
            stream(
                if mask {
                    "/Type /XObject /Subtype /Image /Width 1 /Height 1 /ColorSpace /DeviceRGB /BitsPerComponent 8 /SMask 6 0 R"
                } else {
                    "/Type /XObject /Subtype /Image /Width 1 /Height 1 /ColorSpace /DeviceRGB /BitsPerComponent 8"
                },
                "abc",
            ),
            stream("/Type /XObject /Subtype /Image /Width 64 /Height 64 /ColorSpace /DeviceGray /BitsPerComponent 8", &"m".repeat(64 * 64)),
        ];
        pdf_of("/XObject << /Im1 5 0 R >>", "q 10 0 0 10 0 0 cm /Im1 Do Q", &objects).size()
    };
    assert!(image(true) >= image(false) + 64 * 64 * size::PIXEL_BYTES, "{} {}", image(true), image(false));
}

#[test]
fn svg_export_sizes_a_glyphs_paint_by_the_glyph_as_displayed() {
    let doc = pdf_of(
        "/Pattern << /S1 6 0 R >> /Font << /F1 5 0 R >>",
        "/Pattern cs /S1 scn BT /F1 12 Tf 20 50 Td (O) Tj ET",
        &[HELVETICA.to_string(), AXIAL.to_string()],
    );
    let svg = doc.svg().expect("an SVG");
    // The glyph is about 9 pt wide: its raster is about that, not one the size of the font's units.
    assert!(svg.len() < 20_000 && doc.size() < 40_000 && doc.size() >= svg.len() as u64, "{} {}", svg.len(), doc.size());
}

#[test]
fn svg_export_writes_a_background_alpha_as_a_fraction() {
    let pdf = svg_page("/MediaBox [0 0 200 100]", "");
    let doc = open_slice(&pdf.0, None).expect("a PDF");
    let page = doc.pages().first().expect("a page");
    let options = Options { background: [255, 0, 0, 128], ..Default::default() };
    let svg = page_to_svg(page, &Default::default(), &options).expect("an SVG");
    assert!(svg.contains("rgba(255, 0, 0, 0.50"), "{svg}");
}

#[test]
fn svg_export_keeps_masks_of_other_dimensions_apart() {
    // A 1×4 and a 2×2 image mask of the same (empty) samples, drawn so each gets the same
    // transform, filled with a pattern: two masks, not one shared by both.
    let objects = [
        stream("/Type /XObject /Subtype /Image /ImageMask true /Width 1 /Height 4 /BitsPerComponent 1", "\0\0\0\0"),
        stream("/Type /XObject /Subtype /Image /ImageMask true /Width 2 /Height 2 /BitsPerComponent 1", "\0\0"),
        AXIAL.to_string(),
    ];
    let content = "/Pattern cs /S1 scn q 4 0 0 8 0 0 cm /A Do Q q 8 0 0 4 0 4 cm /B Do Q";
    let svg = pdf_of("/XObject << /A 5 0 R /B 6 0 R >> /Pattern << /S1 7 0 R >>", content, &objects).svg().expect("an SVG");
    assert_eq!(svg.matches("<mask ").count(), 2, "{svg}");
}

#[test]
fn svg_export_repeats_a_tiling_cell_by_its_steps() {
    let svg = paint_page("/Pattern cs /P1 scn 0 0 200 100 re f").svg().expect("an SVG");
    assert!(svg.contains("<pattern ") && svg.contains("width=\"40\"") && svg.contains("height=\"50\""), "{svg}");
}

#[test]
fn svg_region_keeps_a_stroked_glyph_whose_stroke_reaches_it() {
    // A 12 pt I at x=20 with a 2 pt stroke (a miter limit of 10): the stroke reaches about 10 pt,
    // whatever the glyph transform; the area starts about 7 pt from the glyph.
    let doc = svg_page("/MediaBox [0 0 200 100]", "BT /F1 12 Tf 1 Tr 2 w 20 50 Td (I) Tj ET");
    let svg = doc.region([30.0, 0.0, 100.0, 100.0]).expect("an SVG");
    assert!(svg.contains("<use "), "{svg}");
}

#[test]
fn svg_size_charges_the_space_before_every_close() {
    // One compound path of 10,000 closed rectangles: each `Z` is written after a space.
    let doc = svg_page("/MediaBox [0 0 200 100]", &format!("{}f", "0 0 1 1 re ".repeat(10_000)));
    let svg = doc.svg().expect("an SVG");
    assert!(doc.size() >= svg.len() as u64, "{} {}", doc.size(), svg.len());
}

/// Counts the paths it is asked to draw.
#[derive(Default)]
struct CountPaths(usize);

impl<'a> crate::interpret::Device<'a> for CountPaths {
    fn set_soft_mask(&mut self, _: Option<crate::interpret::SoftMask<'a>>) {}
    fn set_blend_mode(&mut self, _: crate::interpret::BlendMode) {}
    fn draw_path(&mut self, _: &kurbo::BezPath, _: kurbo::Affine, _: &crate::interpret::Paint<'a>, _: &crate::interpret::PathDrawMode) {
        self.0 += 1;
    }
    fn push_clip_path(&mut self, _: &crate::interpret::ClipPath) {}
    fn push_transparency_group(&mut self, _: f32, _: Option<crate::interpret::SoftMask<'a>>, _: crate::interpret::BlendMode) {}
    fn draw_glyph(
        &mut self,
        _: &crate::interpret::font::Glyph<'a>,
        _: kurbo::Affine,
        _: kurbo::Affine,
        _: &crate::interpret::Paint<'a>,
        _: &crate::interpret::GlyphDrawMode,
    ) {
    }
    fn draw_image(&mut self, _: crate::interpret::Image<'a, '_>, _: kurbo::Affine) {}
    fn pop_clip_path(&mut self) {}
    fn pop_transparency_group(&mut self) {}
}

#[test]
fn the_interpreter_stops_for_either_cancel_flag_before_the_next_operator() {
    use std::sync::{Arc, atomic::AtomicBool};
    let doc = svg_page("/MediaBox [0 0 200 100]", &"0 0 10 10 re f ".repeat(50));
    let pdf = open_slice(&doc.0, None).expect("a PDF");
    let page = pdf.pages().first().expect("a page");
    let drawn = |first: bool, second: bool| {
        let settings = crate::interpret::InterpreterSettings {
            cancelled: Some(Arc::new(AtomicBool::new(first))),
            also_cancelled: vec![Arc::new(AtomicBool::new(false)), Arc::new(AtomicBool::new(second))],
            ..Default::default()
        };
        let (w, h) = page.render_dimensions();
        let cache = crate::interpret::InterpreterCache::new();
        let mut ctx = crate::interpret::Context::new(
            crate::interpret::TransformExt::to_kurbo(&page.initial_transform(true)),
            kurbo::Rect::new(0.0, 0.0, w.into(), h.into()),
            &cache,
            page.xref(),
            settings,
        );
        let mut count = CountPaths::default();
        crate::interpret::interpret_page(page, &mut ctx, &mut count);
        count.0
    };
    assert_eq!(drawn(false, false), 50);
    assert_eq!(drawn(true, false), 0);
    assert_eq!(drawn(false, true), 0, "every further flag stops the operator loop as well");
}

/// A 200×100 page filled with a tiling pattern whose 20×20 box is repeated by `step`, its cell a red 5×5 square at the box's right edge.
fn stepped_tiles(step: u32) -> Doc {
    let stream = |dict: &str, data: &str| format!("<< {dict} /Length {} >> stream\n{data}\nendstream", data.len());
    let objects = [
        "<< /Type /Catalog /Pages 2 0 R >>".to_string(),
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_string(),
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 100] /Contents 4 0 R /Resources << /Pattern << /P1 5 0 R >> >> >>".to_string(),
        stream("", "/Pattern cs /P1 scn 0 0 200 100 re f"),
        stream(
            &format!("/PatternType 1 /PaintType 1 /TilingType 1 /BBox [0 0 20 20] /XStep {step} /YStep {step} /Resources << >>"),
            "1 0 0 rg 15 0 5 5 re f",
        ),
    ];
    let mut pdf = String::from("%PDF-1.7\n");
    for (i, o) in objects.iter().enumerate() {
        pdf += &format!("{} 0 obj {o} endobj\n", i + 1);
    }
    pdf += "trailer << /Root 1 0 R >>\n%%EOF";
    Doc(pdf.into_bytes())
}

#[test]
fn svg_export_draws_the_neighbouring_cells_that_reach_into_a_small_step_tile() {
    // The box is 20 wide and the steps 10, so each tile also holds what its neighbours' cells draw into it.
    let doc = stepped_tiles(10);
    let svg = doc.svg().expect("an SVG");
    assert_eq!(svg.matches("fill=\"#ff0000\"").count(), 4, "the cell and its three neighbours that reach the tile: {svg}");
    // The neighbours are the cells one step before it, so they sit left of and below the tile's corner.
    for shift in ["translate(-10 -0)", "translate(-0 -10)", "translate(-10 -10)"] {
        assert!(svg.contains(shift), "{shift}: {svg}");
    }
    assert!(doc.size() >= svg.len() as u64, "{} {}", doc.size(), svg.len());
    // Eight steps a side is the most laid out; past it the page is refused, not drawn wrongly.
    assert_eq!(stepped_tiles(3).svg().expect("an SVG").matches("fill=\"#ff0000\"").count(), 49);
    assert_eq!(stepped_tiles(1).svg(), Err(Error::TilingOverlap));
    assert_eq!(stepped_tiles(20).svg().expect("an SVG").matches("fill=\"#ff0000\"").count(), 1, "a step as big as the box draws the cell once");
}

#[test]
fn svg_size_covers_a_cancelling_caller_whose_second_flag_is_the_one_set() {
    use std::sync::{Arc, atomic::AtomicBool};
    let doc = svg_page("/MediaBox [0 0 200 100]", &"0 0 10 10 re f ".repeat(50));
    let pdf = open_slice(&doc.0, None).expect("a PDF");
    let page = pdf.pages().first().expect("a page");
    let (w, h) = page.render_dimensions();
    let settings = crate::interpret::InterpreterSettings {
        cancelled: Some(Arc::new(AtomicBool::new(false))),
        also_cancelled: vec![Arc::new(AtomicBool::new(true))],
        ..Default::default()
    };
    assert_eq!(size::estimate(page, w, h, &settings, u64::MAX), Ok(0));
}

#[test]
fn svg_size_counts_the_indentation_of_nested_clips() {
    // 64 strictly shrinking clips stay open, and every element under them is nested that deep.
    let clips: String = (1..=64).map(|i| format!("0 0 {} {} re W n ", 200 - i, 100 - i)).collect();
    let doc = svg_page("/MediaBox [0 0 200 100]", &format!("{clips}{}", "0 0 m 1 0 l 0 1 l h f ".repeat(1000)));
    let svg = doc.svg().expect("an SVG");
    assert!(doc.size() >= svg.len() as u64, "{} {}", doc.size(), svg.len());
    assert!(!svg.contains('\n'), "nothing is indented, so a draw costs the same at any depth");
}

#[test]
fn svg_size_counts_a_long_transform_on_every_draw() {
    let doc = svg_page(
        "/MediaBox [0 0 200 100]",
        &format!(
            "0.0000000000000000000000000001 0.5 0 0.0000000000000000000000000001 1000000000000000000000000000000 1000000000000000000000000000000 cm {}",
            "0 0 10 10 re f ".repeat(200)
        ),
    );
    let svg = doc.svg().expect("an SVG");
    assert!(svg.contains("transform=\"matrix("), "{svg}");
    assert!(doc.size() >= svg.len() as u64, "{} {}", doc.size(), svg.len());
}

#[test]
fn svg_export_defines_the_shading_every_overlapping_cell_uses() {
    // The box is 20 wide, the steps 10: four cells reach the tile, each with its shading
    // translated, so each shading has a key of its own.
    let objects = [
        stream(
            "/PatternType 1 /PaintType 1 /TilingType 1 /BBox [0 0 20 20] /XStep 10 /YStep 10 /Resources << /Pattern << /S1 6 0 R >> >>",
            "/Pattern cs /S1 scn 0 0 20 20 re f",
        ),
        AXIAL.to_string(),
    ];
    let svg = pdf_of("/Pattern << /P1 5 0 R >>", "/Pattern cs /P1 scn 0 0 200 100 re f", &objects).svg().expect("an SVG");
    let refs: Vec<&str> = svg.split("href=\"#").skip(1).filter_map(|s| s.split('"').next()).collect();
    assert!(refs.len() >= 4, "{svg}");
    for id in refs {
        assert!(svg.contains(&format!("id=\"{id}\"")), "#{id} has no definition: {svg}");
    }
}

#[test]
fn svg_export_places_a_tile_at_its_boxs_own_origin() {
    // The cell is drawn from the box corner, so the tile is moved to the box origin (10, 10) in page space.
    let objects =
        [stream("/PatternType 1 /PaintType 1 /TilingType 1 /BBox [10 10 30 30] /XStep 40 /YStep 50 /Resources << >>", "1 0 0 rg 10 10 5 5 re f")];
    let svg = pdf_of("/Pattern << /P1 5 0 R >>", "/Pattern cs /P1 scn 0 0 200 100 re f", &objects).svg().expect("an SVG");
    assert!(svg.contains("patternTransform=\"matrix(1 0 0 1 10 10)\""), "{svg}");
}

/// A page filled with a tiling pattern whose box is `bbox` and whose step is 10.
fn boxed_tiles(bbox: &str) -> Doc {
    let stream = |dict: &str, data: &str| format!("<< {dict} /Length {} >> stream\n{data}\nendstream", data.len());
    let objects = [
        "<< /Type /Catalog /Pages 2 0 R >>".to_string(),
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_string(),
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 100] /Contents 4 0 R /Resources << /Pattern << /P1 5 0 R >> >> >>".to_string(),
        stream("", "/Pattern cs /P1 scn 0 0 200 100 re f"),
        stream(&format!("/PatternType 1 /PaintType 1 /TilingType 1 /BBox [{bbox}] /XStep 10 /YStep 10 /Resources << >>"), "1 0 0 rg 0 0 5 5 re f"),
    ];
    let mut pdf = String::from("%PDF-1.7\n");
    for (i, o) in objects.iter().enumerate() {
        pdf += &format!("{} 0 obj {o} endobj\n", i + 1);
    }
    pdf += "trailer << /Root 1 0 R >>\n%%EOF";
    Doc(pdf.into_bytes())
}

#[test]
fn svg_export_refuses_a_tile_box_too_wide_to_count_its_overlap() {
    // A real past f32::MAX reads as infinite; the box then reaches over no countable number of steps.
    let huge = format!("0 0 1{} 20", "0".repeat(45));
    assert_eq!(boxed_tiles(&huge).svg(), Err(Error::TilingOverlap));
    assert!(boxed_tiles("0 0 20 20").svg().is_ok());
}

/// A page painting one pattern (no overlap) that paints `inner` different 20x20 patterns of step 3 (49 cells each).
fn nested_tiles(inner: usize) -> Doc {
    let stream = |dict: &str, data: &str| format!("<< {dict} /Length {} >> stream\n{data}\nendstream", data.len());
    let names: String = (0..inner).map(|i| format!("/I{i} {} 0 R ", 6 + i)).collect();
    let paints: String = (0..inner).map(|i| format!("/Pattern cs /I{i} scn 0 0 20 20 re f ")).collect();
    let mut objects = vec![
        "<< /Type /Catalog /Pages 2 0 R >>".to_string(),
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_string(),
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 100] /Contents 4 0 R /Resources << /Pattern << /P1 5 0 R >> >> >>".to_string(),
        stream("", "/Pattern cs /P1 scn 0 0 200 100 re f"),
        stream(
            &format!("/PatternType 1 /PaintType 1 /TilingType 1 /BBox [0 0 200 100] /XStep 200 /YStep 200 /Resources << /Pattern << {names}>> >>"),
            &paints,
        ),
    ];
    for i in 0..inner {
        objects.push(stream(
            &format!(
                "/PatternType 1 /PaintType 1 /TilingType 1 /BBox [0 0 20 20] /XStep 3 /YStep 3 /Matrix [1 0 0 1 {} 0] /Resources << >>",
                i as f32 / 100.0
            ),
            &format!("1 0 0 rg {i} 0 1 1 re f"),
        ));
    }
    let mut pdf = String::from("%PDF-1.7\n");
    for (i, o) in objects.iter().enumerate() {
        pdf += &format!("{} 0 obj {o} endobj\n", i + 1);
    }
    pdf += "trailer << /Root 1 0 R >>\n%%EOF";
    Doc(pdf.into_bytes())
}

#[test]
fn svg_export_draws_every_cell_of_nested_patterns_once_discovery_is_done() {
    // Finding the cells' resources and writing them are separate passes over the same cells.
    let svg = nested_tiles(600).svg().expect("an SVG");
    assert_eq!(svg.matches("fill=\"#ff0000\"").count(), 600 * 49);
}
