//! `inspect`: what a page paints, read back from hand-written content streams.
#![cfg(feature = "read")]
use craft_pdf::inspect::{Error, PageContent, PageRect, inspect};

/// A PDF of `objects` (object 1 the catalog, 2 the pages, 3 the page), with a correct
/// cross-reference table.
fn pdf_of(objects: &[String]) -> Vec<u8> {
    let mut out = b"%PDF-1.7\n".to_vec();
    let mut offsets = Vec::new();
    for (i, o) in objects.iter().enumerate() {
        offsets.push(out.len());
        out.extend_from_slice(format!("{} 0 obj\n{o}\nendobj\n", i + 1).as_bytes());
    }
    let xref = out.len();
    out.extend_from_slice(format!("xref\n0 {}\n0000000000 65535 f \n", objects.len() + 1).as_bytes());
    for o in offsets {
        out.extend_from_slice(format!("{o:010} 00000 n \n").as_bytes());
    }
    out.extend_from_slice(format!("trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n", objects.len() + 1).as_bytes());
    out
}

/// The one page of a PDF whose page dictionary adds `page` and whose content is `content`.
fn one_page(page: &str, content: &str) -> PageContent {
    let pdf = pdf_of(&[
        "<< /Type /Catalog /Pages 2 0 R >>".into(),
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".into(),
        format!("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 100 200] {page} /Contents 4 0 R >>"),
        format!("<< /Length {} >>\nstream\n{content}\nendstream", content.len()),
    ]);
    match inspect(&pdf, Some(0)) {
        Ok(mut pages) if pages.len() == 1 => pages.remove(0),
        other => panic!("one page: {other:?}"),
    }
}

fn inside(inner: PageRect, outer: PageRect) -> bool {
    let eps = 1e-6;
    inner[0] >= outer[0] - eps
        && inner[1] >= outer[1] - eps
        && inner[0] + inner[2] <= outer[0] + outer[2] + eps
        && inner[1] + inner[3] <= outer[1] + outer[3] + eps
}

#[test]
fn overprint_follows_the_graphics_state_and_a_clip_bounds_what_follows() {
    let gs = "/Resources << /ExtGState << /Op << /OP true >> /Fo << /OP false /op true >> >> >>";
    let content = "10 10 20 20 re S  q /Op gs 40 10 20 20 re S 40 40 20 20 re f Q  q /Fo gs 10 40 20 20 re B Q  \
                   q 10 100 30 30 re W n 0 90 80 80 re f Q  70 100 20 20 re f";
    let page = one_page(gs, content);
    assert_eq!(page.paths.len(), 6, "{page:?}");
    let [plain, op_stroke, op_fill, fill_only, clipped, after] = [0, 1, 2, 3, 4, 5].map(|i| page.paths[i].clone());
    assert!(plain.stroke && !plain.overprint_stroke, "{plain:?}");
    assert!(op_stroke.overprint_stroke, "/OP sets stroke overprint: {op_stroke:?}");
    assert!(op_fill.overprint_fill, "/OP without /op sets fill overprint too: {op_fill:?}");
    assert!(fill_only.overprint_fill && !fill_only.overprint_stroke, "/op and /OP apart: {fill_only:?}");

    assert_eq!(page.clips.len(), 1, "{:?}", page.clips);
    let clip = clipped.clip.unwrap_or_else(|| panic!("the fill inside q … Q is clipped: {clipped:?}"));
    assert!(inside(clip, clipped.rect) && clip[2] < clipped.rect[2], "the clip is smaller than the fill: {clipped:?}");
    assert!(after.clip.is_none(), "Q ends the clip: {after:?}");
}

#[test]
fn text_runs_down_the_page_and_invisible_text_is_left_out() {
    let content = "BT 12 TL 1 0 0 1 20 150 Tm (a) Tj T* (b) Tj 3 Tr (hidden) Tj 1 Tr 0 -20 Td (c) Tj ET";
    let page = one_page("", content);
    assert_eq!(page.texts.len(), 3, "invisible text is not listed: {page:?}");
    let [a, b, c] = [0, 1, 2].map(|i| page.texts[i].clone());
    assert!(a.at[1] < b.at[1] && b.at[1] < c.at[1], "each line sits lower on the page: {page:?}");
    assert!(a.fill && !a.stroke && c.stroke && !c.fill, "render modes 0 and 1: {page:?}");
}

#[test]
fn a_turned_page_reports_its_turned_size() {
    let content = "0 20 10 10 re f";
    let (flat, turned) = (one_page("", content), one_page("/Rotate 90", content));
    assert!(flat.size[1] > flat.size[0] && turned.size[0] > turned.size[1], "{:?} {:?}", flat.size, turned.size);
    let (f, t) = (flat.paths[0].rect, turned.paths[0].rect);
    assert!(f[1] > f[0] && t[0] > t[1], "a square on the left edge moves to the top edge: {f:?} {t:?}");
}

#[test]
fn a_page_past_the_last_is_an_error() {
    let pdf = pdf_of(&[
        "<< /Type /Catalog /Pages 2 0 R >>".into(),
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".into(),
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 100 100] >>".into(),
    ]);
    assert!(matches!(inspect(&pdf, Some(1)), Err(Error::PageIndex { index: 1, count: 1 })));
}

/// A form that draws itself ten times stops the walk at the form depth bound, with `truncated`,
/// instead of running for 10^12 form bodies.
#[test]
fn a_form_that_draws_itself_ends_the_walk_as_truncated() {
    let body = "/F Do ".repeat(10);
    let pdf = pdf_of(&[
        "<< /Type /Catalog /Pages 2 0 R >>".into(),
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".into(),
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 100 100] /Resources << /XObject << /F 5 0 R >> >> /Contents 4 0 R >>".into(),
        "<< /Length 5 >>\nstream\n/F Do\nendstream".into(),
        format!("<< /Type /XObject /Subtype /Form /BBox [0 0 100 100] /Length {} >>\nstream\n{body}\nendstream", body.len()),
    ]);
    let pages = inspect(&pdf, Some(0)).unwrap_or_else(|e| panic!("{e}"));
    assert!(pages[0].truncated, "{:?}", pages[0]);
}

/// A page whose content stream does not decode is reported as not read, not as a page that paints
/// nothing.
#[test]
fn content_that_does_not_decode_is_truncated() {
    let garbage = "not flate data";
    let pdf = pdf_of(&[
        "<< /Type /Catalog /Pages 2 0 R >>".into(),
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".into(),
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 100 100] /Contents 4 0 R >>".into(),
        format!("<< /Filter /FlateDecode /Length {} >>\nstream\n{garbage}\nendstream", garbage.len()),
    ]);
    let pages = inspect(&pdf, Some(0)).unwrap_or_else(|e| panic!("{e}"));
    assert!(pages[0].truncated, "{:?}", pages[0]);
}
