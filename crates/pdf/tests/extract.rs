//! Integration tests of craft-pdf: a page's content as paths, images and lines of text.

#![cfg(all(feature = "extract", feature = "test-support"))]

use craft_pdf::extract::{self, Error, Item, Limits, TextLine};
use craft_pdf::testing::Pdf;
use kurbo::{Point, Rect, Shape as _};

type TestResult = Result<(), Box<dyn std::error::Error>>;

/// Back to front: an even-odd filled square with a hole, a stroked line, an image at half
/// opacity, "Hello" and "world" on one baseline (the gap between them made by `TJ` kerning, with
/// a small kern inside "world"), and a smaller second line below in a subset-named font.
const CONTENT: &[u8] = b"0 0 1 rg 20 20 100 100 re 40 40 20 20 re f*
1 0 0 RG 2 w 20 150 m 200 150 l S
q /Half gs 80 0 0 40 150 20 cm /Im1 Do Q
BT /F1 12 Tf 20 180 Td (Hello) Tj [-300 (w) 30 (orld)] TJ /F2 9 Tf 0 -20 Td (Second line) Tj ET";

fn page() -> Vec<u8> {
    Pdf::new()
        .obj("<< /Type /Catalog /Pages 2 0 R >>")
        .obj("<< /Type /Pages /Kids [3 0 R] /Count 1 >>")
        .obj(
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 300 200] /Contents 4 0 R /Resources << /Font << /F1 5 0 R /F2 6 0 R >> \
             /XObject << /Im1 7 0 R >> /ExtGState << /Half << /ca 0.5 >> >> >> >>",
        )
        .stream("", CONTENT)
        .obj("<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica-Bold >>")
        .obj("<< /Type /Font /Subtype /Type1 /BaseFont /ABCDEF+Helvetica >>")
        .stream("/Type /XObject /Subtype /Image /Width 2 /Height 1 /ColorSpace /DeviceRGB /BitsPerComponent 8", [255, 0, 0, 0, 0, 255])
        .build()
}

fn text(line: &TextLine) -> String {
    line.runs.iter().map(|run| run.text.as_str()).collect()
}

fn inside(outer: Rect, inner: Rect) -> bool {
    outer.union(inner) == outer
}

#[cfg_attr(target_arch = "wasm32", wasm_bindgen_test::wasm_bindgen_test)]
#[cfg_attr(not(target_arch = "wasm32"), test)]
fn a_page_reads_as_paths_an_image_and_lines_of_text_in_paint_order() -> TestResult {
    let document = extract::extract(&page(), Limits::default())?;
    let page = document.pages.first().ok_or("no page")?;
    let bounds = Rect::from_origin_size(Point::ORIGIN, page.size);
    let [Item::Path(square), Item::Path(line), Item::Image(image), Item::Text(first), Item::Text(second)] = page.items.as_slice() else {
        return Err(format!("items out of paint order: {:?}", page.items).into());
    };

    assert!(square.even_odd && square.fill.is_some() && square.stroke.is_none());
    assert!(inside(bounds, square.path.bounding_box()), "the square lies on the page, y pointing down");
    let (_, stroke) = line.stroke.as_ref().ok_or("the line is stroked")?;
    assert!(line.fill.is_none() && stroke.width > 0.0);

    let placed = image.xf.transform_rect_bbox(Rect::new(0.0, 0.0, f64::from(image.width), f64::from(image.height)));
    assert!(inside(bounds, placed) && placed.width() > placed.height(), "{placed:?}");
    let alphas: Vec<u8> = image.rgba.iter().skip(3).step_by(4).copied().collect();
    assert!(alphas.len() == 2 && alphas.iter().all(|&alpha| alpha > 0 && alpha < 255), "the image keeps its half opacity: {alphas:?}");

    assert_eq!(text(first), "Hello world");
    assert_eq!(text(second), "Second line");
    assert!(second.origin.y > first.origin.y && second.bounds.y0 >= first.bounds.y0, "the second line is below the first");
    let (bold, plain) = (first.runs.first().ok_or("a run")?, second.runs.first().ok_or("a run")?);
    assert!(bold.bold && !plain.bold && bold.size > plain.size);
    assert_eq!(plain.font_name, "Helvetica", "the subset prefix is stripped");
    assert!(document.warnings.is_empty(), "{:?}", document.warnings);
    Ok(())
}

#[cfg_attr(target_arch = "wasm32", wasm_bindgen_test::wasm_bindgen_test)]
#[cfg_attr(not(target_arch = "wasm32"), test)]
fn damaged_or_oversized_input_is_refused_without_panicking() {
    assert!(extract::extract(b"%PDF-1.7\nnot a pdf", Limits::default()).is_err());
    let bytes = page();
    for cut in (0..bytes.len()).step_by(41) {
        let _ = extract::extract(bytes.get(..cut).unwrap_or_default(), Limits::default());
    }
    let few = Limits { max_items: 2, ..Limits::default() };
    assert!(matches!(extract::extract(&bytes, few), Err(Error::OutputLimit)));
    assert!(matches!(extract::extract_page(&bytes, 1, Limits::default()), Err(Error::PageIndex { .. })));
}
