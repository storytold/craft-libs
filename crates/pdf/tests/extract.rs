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
/// 2×1 RGB image, `/Half` sets fill alpha 0.5. `/F4` is a font named `BlackadderITC`, `/Fm1` a
/// form that paints a square, `/Im2` a 1×1 image with a 2×2 soft mask, `/Clear` sets fill alpha 0
/// and `/Mask` a soft mask.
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
             /Font << /F1 5 0 R /F2 6 0 R /F3 8 0 R /F4 10 0 R >> /XObject << /Im1 7 0 R /Fm1 11 0 R /Im2 14 0 R >> \
             /ExtGState << /Half << /ca 0.5 >> /Clear << /ca 0 >> /Mask << /SMask << /Type /Mask /S /Luminosity /G 12 0 R >> >> >> >> >>"
        ))
        .stream("", content)
        .obj("<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica-Bold >>")
        .obj("<< /Type /Font /Subtype /Type1 /BaseFont /ABCDEF+Helvetica >>")
        .stream("/Type /XObject /Subtype /Image /Width 2 /Height 1 /ColorSpace /DeviceRGB /BitsPerComponent 8", [255, 0, 0, 0, 0, 255])
        .obj("<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /ToUnicode 9 0 R >>")
        .stream("", cmap)
        .obj("<< /Type /Font /Subtype /Type1 /BaseFont /BlackadderITC >>")
        .stream("/Type /XObject /Subtype /Form /BBox [0 0 300 200]", "0 0 1 rg 100 50 50 50 re f")
        .stream("/Type /XObject /Subtype /Form /BBox [0 0 300 200] /Group << /S /Transparency /CS /DeviceGray >>", "1 g 0 0 300 200 re f")
        .stream("/Type /XObject /Subtype /Image /Width 2 /Height 2 /ColorSpace /DeviceGray /BitsPerComponent 8", [255, 0, 0, 255])
        .stream("/Type /XObject /Subtype /Image /Width 1 /Height 1 /ColorSpace /DeviceRGB /BitsPerComponent 8 /SMask 13 0 R", [255, 0, 0])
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
    // The font's name ("Helvetica") is held by the run too.
    let exact = Limits { max_text_bytes: 100 + "Helvetica".len(), ..Limits::default() };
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

fn extract_one(page: &str, content: &[u8]) -> Result<extract::Page, Box<dyn std::error::Error>> {
    let document = extract::extract(&pdf(page, content), Limits::default())?;
    document.pages.into_iter().next().ok_or_else(|| "no page".into())
}

fn lines(page: &extract::Page) -> Vec<&TextLine> {
    page.items.iter().filter_map(|item| if let Item::Text(line) = item { Some(line) } else { None }).collect()
}

/// A clip in the page's own coordinates must not hide a form drawn under it when the crop box
/// is away from the origin.
#[cfg_attr(target_arch = "wasm32", wasm_bindgen_test::wasm_bindgen_test)]
#[cfg_attr(not(target_arch = "wasm32"), test)]
fn a_form_under_a_clip_survives_an_offset_crop_box() -> TestResult {
    let page = extract_one("/CropBox [100 50 250 150]", b"q 100 50 150 100 re W n /Fm1 Do Q")?;
    assert!(page.items.iter().any(|item| matches!(item, Item::Path(_))), "{:?}", page.items);
    Ok(())
}

#[cfg_attr(target_arch = "wasm32", wasm_bindgen_test::wasm_bindgen_test)]
#[cfg_attr(not(target_arch = "wasm32"), test)]
fn letter_spaced_text_has_no_word_spaces() -> TestResult {
    let page = extract_one("", b"BT /F1 12 Tf 4 Tc 20 100 Td (Heading) Tj ET")?;
    let [line] = lines(&page).as_slice().try_into().map_err(|_| "one line expected")?;
    assert_eq!(text(line), "Heading");
    Ok(())
}

/// Justified `TJ` text has the same gap at every word, so a one-letter word gives two equal
/// gaps in a row: they are word spaces, not letter spacing.
#[cfg_attr(target_arch = "wasm32", wasm_bindgen_test::wasm_bindgen_test)]
#[cfg_attr(not(target_arch = "wasm32"), test)]
fn equal_word_gaps_around_a_one_letter_word_keep_their_spaces() -> TestResult {
    let page = extract_one("", b"BT /F1 12 Tf 20 100 Td [(This)-333(is)-333(a)-333(test)-333(of)-333(it)] TJ ET")?;
    let [line] = lines(&page).as_slice().try_into().map_err(|_| "one line expected")?;
    assert_eq!(text(line), "This is a test of it");
    Ok(())
}

/// Text only the stroke paints takes the stroke paint; text clipped into by `7 Tr` is kept, as
/// invisible text.
#[cfg_attr(target_arch = "wasm32", wasm_bindgen_test::wasm_bindgen_test)]
#[cfg_attr(not(target_arch = "wasm32"), test)]
fn filled_and_stroked_text_with_a_transparent_fill_takes_the_stroke_paint() -> TestResult {
    let page = extract_one("", b"BT /F1 12 Tf /Clear gs 1 0 0 RG 2 Tr 20 100 Td (Hi) Tj ET")?;
    let [line] = lines(&page).as_slice().try_into().map_err(|_| "one line expected")?;
    let run = line.runs.first().ok_or("a run")?;
    assert_eq!(text(line), "Hi");
    assert!(run.fill.rgba[3] > 0 && !run.invisible, "{run:?}");

    let page = extract_one("", b"BT /F1 40 Tf 7 Tr 20 100 Td (Title) Tj ET")?;
    let [line] = lines(&page).as_slice().try_into().map_err(|_| "one line expected")?;
    assert_eq!(text(line), "Title");
    assert!(line.runs.iter().all(|run| run.invisible));
    Ok(())
}

#[cfg_attr(target_arch = "wasm32", wasm_bindgen_test::wasm_bindgen_test)]
#[cfg_attr(not(target_arch = "wasm32"), test)]
fn one_soft_mask_is_counted_once_and_a_larger_mask_keeps_its_shape() -> TestResult {
    let page = extract_one("", b"/Mask gs 0 0 1 rg 1 0 0 RG 10 10 50 50 re B 80 10 50 50 re f")?;
    assert_eq!(page.dropped.soft_masks, 1);
    let page = extract_one("", b"q 40 0 0 40 20 20 cm /Im2 Do Q")?;
    let Some(Item::Image(image)) = page.items.first() else { return Err(format!("items: {:?}", page.items).into()) };
    assert!(image.width >= 2 && image.height >= 2, "the 1×1 image takes its 2×2 mask's size: {}×{}", image.width, image.height);
    let alphas: Vec<u8> = image.rgba.iter().skip(3).step_by(4).copied().collect();
    assert!(alphas.contains(&0) && alphas.contains(&255), "{alphas:?}");
    Ok(())
}

#[cfg_attr(target_arch = "wasm32", wasm_bindgen_test::wasm_bindgen_test)]
#[cfg_attr(not(target_arch = "wasm32"), test)]
fn font_names_count_against_the_text_budget_and_names_without_a_separator_keep_a_plain_face() -> TestResult {
    // Two runs (the colour changes), each holding the 14 bytes of "Helvetica-Bold".
    let two_runs = pdf("", b"BT /F1 12 Tf 20 100 Td (A) Tj 1 0 0 rg (B) Tj ET");
    assert!(extract::extract(&two_runs, Limits { max_text_bytes: 30, ..Limits::default() }).is_ok());
    assert!(matches!(extract::extract(&two_runs, Limits { max_text_bytes: 29, ..Limits::default() }), Err(Error::OutputLimit)));

    let page = extract_one("", b"BT /F4 12 Tf 20 100 Td (A) Tj ET")?;
    let [line] = lines(&page).as_slice().try_into().map_err(|_| "one line expected")?;
    assert!(line.runs.iter().all(|run| !run.bold), "{:?}", line.runs);
    Ok(())
}

#[cfg_attr(target_arch = "wasm32", wasm_bindgen_test::wasm_bindgen_test)]
#[cfg_attr(not(target_arch = "wasm32"), test)]
fn extract_page_limits_the_page_not_the_page_count() -> TestResult {
    let bytes = pdf("", CONTENT);
    let none = Limits { max_pages: 0, ..Limits::default() };
    assert!(matches!(extract::extract(&bytes, none), Err(Error::Pages { .. })));
    assert!(extract::extract_page(&bytes, 0, none).is_ok());
    Ok(())
}

#[cfg_attr(target_arch = "wasm32", wasm_bindgen_test::wasm_bindgen_test)]
#[cfg_attr(not(target_arch = "wasm32"), test)]
fn clips_past_the_tracked_depth_are_counted_when_pushed() -> TestResult {
    // Each clip is a little smaller than the one outside it, and all contain the fill.
    let mut content: Vec<u8> = (0..300).flat_map(|i| format!("q {0} {0} 250 150 re W n ", f64::from(i) * 0.01).into_bytes()).collect();
    content.extend_from_slice(b"20 20 50 50 re f");
    let page = extract_one("", &content)?;
    assert!(page.dropped.clips > 0 && page.dropped.clips < 300, "{}", page.dropped.clips);
    Ok(())
}
