//! Integration tests of craft-pdf: a page's content as paths, images and lines of text.

#![cfg(all(feature = "extract", feature = "test-support"))]

use craft_pdf::extract::{self, Error, Item, Limits, TextLine};
use craft_pdf::testing::Pdf;
use kurbo::{Point, Rect, Shape as _};

type TestResult = Result<(), Box<dyn std::error::Error>>;

/// Back to front: an even-odd filled square with a hole near the bottom of the page, a stroked
/// line near its top, an image at half opacity, "Hello" and "world" on one baseline (the gap
/// between them made by `TJ` kerning, with a small kern inside "world"), and a smaller second
/// line below in a subset-named font.
const CONTENT: &[u8] = b"0 0 1 rg 20 20 100 100 re 40 40 20 20 re f*
1 0 0 RG 2 w 20 150 m 200 150 l S
q /Half gs 80 0 0 40 150 20 cm /Im1 Do Q
BT /F1 12 Tf 20 180 Td (Hello) Tj [-300 (w) 30 (orld)] TJ /F2 9 Tf 0 -20 Td (Second line) Tj ET";

/// A one-page file with `page` added to the page dictionary. Fonts: `/F1` Helvetica-Bold, `/F2`
/// a Helvetica subset, `/F3` Helvetica whose `ToUnicode` maps `H` to 100 letters. `/Im1` is a
/// 2×1 RGB image, `/Half` sets fill alpha 0.5.
fn pdf(page: &str, content: &[u8]) -> Vec<u8> {
    let long = "0041".repeat(100);
    let cmap = format!(
        "/CIDInit /ProcSet findresource begin 12 dict begin begincmap /CMapName /Long def /CMapType 2 def \
         1 begincodespacerange <00> <FF> endcodespacerange 1 beginbfchar <48> <{long}> endbfchar endcmap \
         CMapName currentdict /CMap defineresource pop end end"
    );
    Pdf::new()
        .obj("<< /Type /Catalog /Pages 2 0 R >>")
        .obj("<< /Type /Pages /Kids [3 0 R] /Count 1 >>")
        .obj(format!(
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 300 200] {page} /Contents 4 0 R /Resources << \
             /Font << /F1 5 0 R /F2 6 0 R /F3 8 0 R >> /XObject << /Im1 7 0 R >> /ExtGState << /Half << /ca 0.5 >> >> >> >>"
        ))
        .stream("", content)
        .obj("<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica-Bold >>")
        .obj("<< /Type /Font /Subtype /Type1 /BaseFont /ABCDEF+Helvetica >>")
        .stream("/Type /XObject /Subtype /Image /Width 2 /Height 1 /ColorSpace /DeviceRGB /BitsPerComponent 8", [255, 0, 0, 0, 0, 255])
        .obj("<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /ToUnicode 9 0 R >>")
        .stream("", cmap)
        .build()
}

fn text(line: &TextLine) -> String {
    line.runs.iter().map(|run| run.text.as_str()).collect()
}

fn inside(outer: Rect, inner: Rect) -> bool {
    outer.union(inner) == outer
}

fn page_rect(page: &extract::Page) -> Rect {
    Rect::from_origin_size(Point::ORIGIN, page.size)
}

#[cfg_attr(target_arch = "wasm32", wasm_bindgen_test::wasm_bindgen_test)]
#[cfg_attr(not(target_arch = "wasm32"), test)]
fn a_page_reads_as_paths_an_image_and_lines_of_text_in_paint_order() -> TestResult {
    let document = extract::extract(&pdf("", CONTENT), Limits::default())?;
    let page = document.pages.first().ok_or("no page")?;
    let bounds = page_rect(page);
    let [Item::Path(square), Item::Path(line), Item::Image(image), Item::Text(first), Item::Text(second)] = page.items.as_slice() else {
        return Err(format!("items out of paint order: {:?}", page.items).into());
    };

    assert!(square.even_odd && square.fill.is_some() && square.stroke.is_none());
    assert!(inside(bounds, square.path.bounding_box()));
    let (_, stroke) = line.stroke.as_ref().ok_or("the line is stroked")?;
    assert!(line.fill.is_none() && stroke.width > 0.0);
    assert!(line.path.bounding_box().y1 < square.path.bounding_box().y0, "the line drawn above the square is above it on the page (y down)");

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

/// Table cells on one baseline: each cell's text stays in front of its own background, and a
/// superscript keeps its raised baseline in the line.
#[cfg_attr(target_arch = "wasm32", wasm_bindgen_test::wasm_bindgen_test)]
#[cfg_attr(not(target_arch = "wasm32"), test)]
fn text_after_a_shape_on_the_same_baseline_paints_in_front_of_it() -> TestResult {
    let content = b"0.9 g 20 90 30 20 re f 0 g BT /F1 12 Tf 22 95 Td (A) Tj ET
0.9 g 32 90 30 20 re f 0 g BT /F1 12 Tf 34 95 Td (B) Tj 4 Ts (2) Tj ET";
    let document = extract::extract(&pdf("", content), Limits::default())?;
    let page = document.pages.first().ok_or("no page")?;
    let [Item::Path(_), Item::Text(a), Item::Path(_), Item::Text(b)] = page.items.as_slice() else {
        return Err(format!("items out of paint order: {:?}", page.items).into());
    };
    assert_eq!((text(a).as_str(), text(b).as_str()), ("A", "B2"));
    let [base, superscript] = b.runs.as_slice() else { return Err(format!("runs: {:?}", b.runs).into()) };
    assert!(superscript.rise > base.rise, "{:?}", b.runs);
    Ok(())
}

/// A page rotated a quarter turn with its crop box away from the origin.
#[cfg_attr(target_arch = "wasm32", wasm_bindgen_test::wasm_bindgen_test)]
#[cfg_attr(not(target_arch = "wasm32"), test)]
fn text_on_a_rotated_cropped_page_lands_inside_it_in_reading_order() -> TestResult {
    let content = b"BT /F1 10 Tf 60 100 Td (Turned text) Tj ET";
    let document = extract::extract(&pdf("/CropBox [50 20 250 180] /Rotate 90", content), Limits::default())?;
    let page = document.pages.first().ok_or("no page")?;
    assert!(page.size.width < page.size.height, "a quarter turn of a wide crop box is tall: {:?}", page.size);
    let [Item::Text(line)] = page.items.as_slice() else { return Err(format!("items: {:?}", page.items).into()) };
    assert_eq!(text(line), "Turned text");
    assert!(inside(page_rect(page), line.bounds), "{:?} on {:?}", line.bounds, page.size);
    assert!(line.rotation.abs() > 1.0, "the baseline turns with the page: {}", line.rotation);
    Ok(())
}

#[cfg_attr(target_arch = "wasm32", wasm_bindgen_test::wasm_bindgen_test)]
#[cfg_attr(not(target_arch = "wasm32"), test)]
fn damaged_or_oversized_input_is_refused_without_panicking() -> TestResult {
    assert!(extract::extract(b"%PDF-1.7\nnot a pdf", Limits::default()).is_err());
    let bytes = pdf("", CONTENT);
    for cut in (0..bytes.len()).step_by(41) {
        let _ = extract::extract(bytes.get(..cut).unwrap_or_default(), Limits::default());
    }
    let few = Limits { max_items: 2, ..Limits::default() };
    assert!(matches!(extract::extract(&bytes, few), Err(Error::OutputLimit)));
    assert!(matches!(extract::extract_page(&bytes, 1, Limits::default()), Err(Error::PageIndex { .. })));

    // One glyph whose Unicode mapping is 100 letters: the text budget counts the letters.
    let long = pdf("", b"BT /F3 12 Tf 20 100 Td (H) Tj ET");
    let document = extract::extract(&long, Limits::default())?;
    let [Item::Text(line)] = document.pages.first().map(|page| page.items.as_slice()).unwrap_or_default() else {
        return Err("one line expected".into());
    };
    assert_eq!(text(line).len(), 100);
    let exact = Limits { max_text_bytes: 100, ..Limits::default() };
    assert!(extract::extract(&long, exact).is_ok(), "text that fits the budget exactly is kept");
    let short = Limits { max_text_bytes: 50, ..Limits::default() };
    assert!(matches!(extract::extract(&long, short), Err(Error::OutputLimit)));
    Ok(())
}

/// Text in rendering mode 2 is filled and then stroked: read once. A later operator drawing
/// other text at the same origin in stroke mode is read too.
#[cfg_attr(target_arch = "wasm32", wasm_bindgen_test::wasm_bindgen_test)]
#[cfg_attr(not(target_arch = "wasm32"), test)]
fn filled_and_stroked_text_reads_once_and_later_operators_still_read() -> TestResult {
    let content = b"BT /F1 12 Tf 20 100 Td (A) Tj 1 Tr 1 0 0 1 20 100 Tm (B) Tj 2 Tr 1 0 0 1 20 50 Tm (Hi) Tj ET";
    let document = extract::extract(&pdf("", content), Limits::default())?;
    let page = document.pages.first().ok_or("no page")?;
    let lines: Vec<String> = page.items.iter().filter_map(|item| if let Item::Text(line) = item { Some(text(line)) } else { None }).collect();
    assert_eq!(lines, ["A", "B", "Hi"]);
    Ok(())
}

/// Clips are counted only where they may cut what is drawn under them.
#[cfg_attr(target_arch = "wasm32", wasm_bindgen_test::wasm_bindgen_test)]
#[cfg_attr(not(target_arch = "wasm32"), test)]
fn clips_count_only_where_they_may_cut() -> TestResult {
    let clips = |content: &[u8]| -> Result<usize, Box<dyn std::error::Error>> {
        let document = extract::extract(&pdf("", content), Limits::default())?;
        Ok(document.pages.first().ok_or("no page")?.dropped.clips)
    };
    assert_eq!(clips(b"q 10 10 280 180 re W n 20 20 50 50 re f Q")?, 0, "a rectangle around the fill cuts nothing");
    assert_eq!(clips(b"q 0 0 100 100 re W n 10 w 1 20 m 1 80 l S Q")?, 1, "the stroke reaches past the clip's edge");
    assert_eq!(clips(b"q 0 0 3 2 re 1 1 3 2 re W n 3.2 0.2 0.5 0.5 re f Q")?, 1, "two overlapping rectangles are not one");
    assert_eq!(clips(b"q 0 0 m 10 0 l 0 0 l 0 10 l h W n 2 2 1 1 re f Q")?, 1, "a contour that retraces its edges is not a rectangle");
    assert_eq!(clips(b"20 20 50 50 re f 30 30 10 10 re W n 20 20 50 50 re S")?, 1, "the stroke joined to the fill is clipped");
    Ok(())
}
