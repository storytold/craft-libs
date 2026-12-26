//! `inspect`: what a page paints, read back from hand-written content streams.
#![cfg(feature = "read")]
use craft_pdf::inspect::{DestinationNameKind, Document, Error, Limits, PageContent, PageRect, StructKid};

/// `inspect` with the default limits, on bytes.
fn inspect(bytes: &[u8], page: Option<usize>) -> Result<Vec<PageContent>, Error> {
    inspect_with(bytes, page, Limits::default())
}

fn inspect_with(bytes: &[u8], page: Option<usize>, limits: Limits) -> Result<Vec<PageContent>, Error> {
    let pdf = craft_pdf::open_slice(bytes, None).unwrap_or_else(|e| panic!("open: {e}"));
    craft_pdf::inspect::inspect(&pdf, page, limits)
}

/// A PDF whose pages have `contents` (each the whole content stream) and share `resources`, with
/// `extra` objects numbered after the pages' content streams.
fn pdf_of_pages(media_box: &str, resources: &str, contents: &[&str], extra: &[String]) -> Vec<u8> {
    let n = contents.len();
    let kids: Vec<String> = (0..n).map(|i| format!("{} 0 R", 3 + i)).collect();
    let mut objects = vec!["<< /Type /Catalog /Pages 2 0 R >>".to_string(), format!("<< /Type /Pages /Kids [{}] /Count {n} >>", kids.join(" "))];
    for i in 0..n {
        objects.push(format!("<< /Type /Page /Parent 2 0 R /MediaBox {media_box} {resources} /Contents {} 0 R >>", 3 + n + i));
    }
    for c in contents {
        objects.push(format!("<< /Length {} >>\nstream\n{c}\nendstream", c.len()));
    }
    objects.extend_from_slice(extra);
    pdf_of(&objects)
}

fn close(a: [f64; 4], b: [f64; 4]) -> bool {
    a.iter().zip(b).all(|(x, y)| (x - y).abs() < 1e-6)
}

/// A PDF of `objects` (object 1 the catalog, 2 the pages, 3 the page), with a correct
/// cross-reference table.
fn pdf_of(objects: &[String]) -> Vec<u8> {
    pdf_of_bytes(&objects.iter().map(|o| o.as_bytes().to_vec()).collect::<Vec<_>>())
}

fn pdf_of_bytes(objects: &[Vec<u8>]) -> Vec<u8> {
    let mut out = b"%PDF-1.7\n".to_vec();
    let mut offsets = Vec::new();
    for (i, o) in objects.iter().enumerate() {
        offsets.push(out.len());
        out.extend_from_slice(format!("{} 0 obj\n", i + 1).as_bytes());
        out.extend_from_slice(o);
        out.extend_from_slice(b"\nendobj\n");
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
fn text_rise_moves_the_baseline_in_rotated_text_space_and_can_reset() {
    // Original fixture: the text matrix rotates the baseline; positive rise moves left on this page.
    let resources = "/Resources << /Font << /F1 << /Type /Font /Subtype /Type1 /BaseFont /Helvetica >> >> >>";
    let content = "BT /F1 12 Tf 0 1 -1 0 30 150 Tm (base) Tj 6 Ts 0 1 -1 0 30 150 Tm (raised) Tj \
                   0 Ts 0 1 -1 0 30 150 Tm (reset) Tj ET";
    let page = one_page(resources, content);
    assert_eq!(page.texts.len(), 3, "{page:?}");
    let [base, raised, reset] = [0, 1, 2].map(|i| page.texts[i].at);
    assert!(raised[0] < base[0], "text-space up follows the rotated baseline: {page:?}");
    assert!((raised[1] - base[1]).abs() < 1e-6, "{page:?}");
    assert!((reset[0] - base[0]).abs() < 1e-6 && (reset[1] - base[1]).abs() < 1e-6, "{page:?}");
}

#[test]
fn a_turned_page_reports_its_turned_size() {
    let content = "0 20 10 10 re f";
    let (flat, turned) = (one_page("", content), one_page("/Rotate 90", content));
    assert!(flat.size[1] > flat.size[0] && turned.size[0] > turned.size[1], "{:?} {:?}", flat.size, turned.size);
    let (f, t) = (flat.paths[0].rect, turned.paths[0].rect);
    assert!(f[1] > f[0] && t[0] > t[1], "a square on the left edge moves to the top edge: {f:?} {t:?}");
}

/// Each turn maps the page's bottom-left square to its own corner of the turned page; a turn the
/// wrong way round lands it elsewhere.
#[test]
fn each_page_turn_puts_a_rect_where_the_turned_page_shows_it() {
    let content = "0 20 10 10 re f";
    for (rotate, want) in
        [("0", [0.0, 170.0, 10.0, 10.0]), ("90", [20.0, 0.0, 10.0, 10.0]), ("180", [90.0, 20.0, 10.0, 10.0]), ("270", [170.0, 90.0, 10.0, 10.0])]
    {
        let page = one_page(&format!("/Rotate {rotate}"), content);
        assert!(close(page.paths[0].rect, want), "/Rotate {rotate}: {:?}", page.paths[0].rect);
    }
}

#[test]
fn positions_count_from_the_trim_box_top_left_and_a_trim_box_without_area_is_ignored() {
    let content = "10 170 10 10 re f";
    let trimmed = one_page("/TrimBox [10 20 90 180]", content);
    assert!(close([trimmed.size[0], trimmed.size[1], 0.0, 0.0], [80.0, 160.0, 0.0, 0.0]), "{:?}", trimmed.size);
    assert!(close(trimmed.paths[0].rect, [0.0, 0.0, 10.0, 10.0]), "at the TrimBox's top-left corner: {trimmed:?}");
    let empty = one_page("/TrimBox [10 20 10 20]", content);
    assert!(close([empty.size[0], empty.size[1], 0.0, 0.0], [100.0, 200.0, 0.0, 0.0]), "the CropBox frames the page: {:?}", empty.size);
    assert!(close(empty.paths[0].rect, [10.0, 20.0, 10.0, 10.0]), "{empty:?}");
}

/// A form draws through its matrix and BBox with the page's resources, and its graphics state ends
/// with it.
#[test]
fn a_form_paints_through_its_matrix_bbox_and_inherited_resources() {
    let resources = "/Resources << /ExtGState << /Op << /OP true >> >> /XObject << /F 5 0 R >> >>";
    let form = "/Op gs 0 0 10 10 re f";
    let pdf = pdf_of(&[
        "<< /Type /Catalog /Pages 2 0 R >>".into(),
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".into(),
        format!("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 100 200] {resources} /Contents 4 0 R >>"),
        "<< /Length 35 >>\nstream\n0 0 10 10 re f /F Do 0 0 10 10 re f\nendstream".into(),
        format!("<< /Type /XObject /Subtype /Form /BBox [0 0 5 5] /Matrix [2 0 0 2 50 0] /Length {} >>\nstream\n{form}\nendstream", form.len()),
    ]);
    let pages = inspect(&pdf, Some(0)).unwrap_or_else(|e| panic!("{e}"));
    let page = &pages[0];
    assert_eq!(page.paths.len(), 3, "{page:?}");
    let [before, drawn, after] = [0, 1, 2].map(|i| page.paths[i].clone());
    assert!(drawn.rect[0] > before.rect[0] && drawn.rect[2] > before.rect[2], "the matrix moves and scales the path: {drawn:?}");
    let clip = drawn.clip.unwrap_or_else(|| panic!("the BBox clips the form: {drawn:?}"));
    assert!(inside(clip, drawn.rect) && clip[2] < drawn.rect[2], "the BBox is narrower than the path: {drawn:?}");
    assert!(drawn.overprint_fill, "the form reads the page's ExtGState: {drawn:?}");
    assert!(!after.overprint_fill && after.clip.is_none(), "the form's state ends with it: {after:?}");
    assert!(!page.truncated, "{page:?}");
}

/// The budgets cover the whole call: a later page gets what earlier pages left.
#[test]
fn the_entry_budget_runs_across_pages() {
    let content = "0 0 1 1 re f ".repeat(10);
    let pdf = pdf_of_pages("[0 0 100 100]", "", &[&content, &content], &[]);
    let pages = inspect_with(&pdf, None, Limits { max_entries: 15, ..Limits::default() }).unwrap_or_else(|e| panic!("{e}"));
    assert!(!pages[0].truncated && pages[0].paths.len() == 10, "{:?}", pages[0]);
    assert!(pages[1].truncated && pages[1].paths.len() < 10, "{:?}", pages[1]);
}

#[test]
fn a_call_that_selects_more_pages_than_the_cap_is_refused() {
    let pdf = pdf_of_pages("[0 0 100 100]", "", &["", "", ""], &[]);
    let limits = Limits { max_pages: 2, ..Limits::default() };
    assert!(matches!(inspect_with(&pdf, None, limits), Err(Error::Pages { count: 3, limit: 2 })));
    assert!(inspect_with(&pdf, Some(2), limits).is_ok(), "one selected page is under the cap");
    let none = Limits { max_pages: 0, ..Limits::default() };
    assert!(matches!(inspect_with(&pdf, Some(0), none), Err(Error::Pages { count: 1, limit: 0 })), "the cap holds for one page too");
}

/// Content cut short is read up to its last whole token, wherever the cut happened: `BT` cut to
/// `B` would paint the path, and `f` followed by a name is whole.
#[test]
fn content_cut_short_is_read_to_its_last_whole_token() {
    let hex: String = "0 0 1 1 re BT".bytes().map(|b| format!("{b:02X}")).collect::<String>() + ">";
    let pdf = pdf_of(&[
        "<< /Type /Catalog /Pages 2 0 R >>".into(),
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".into(),
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 100 100] /Contents 4 0 R >>".into(),
        format!("<< /Filter /ASCIIHexDecode /Length {} >>\nstream\n{hex}\nendstream", hex.len()),
    ]);
    let decoder_cut = Limits { max_decoded_bytes: 12, ..Limits::default() };
    let pages = inspect_with(&pdf, None, decoder_cut).unwrap_or_else(|e| panic!("{e}"));
    assert!(pages[0].truncated && pages[0].paths.is_empty(), "{:?}", pages[0]);

    // Flate cut before its final block: nothing follows, but the `B` may be a cut `BT`.
    let cut = stored_zlib(b"0 0 1 1 re B", false);
    let mut stream = format!("<< /Filter /FlateDecode /Length {} >>\nstream\n", cut.len()).into_bytes();
    stream.extend_from_slice(&cut);
    stream.extend_from_slice(b"\nendstream");
    let pdf = pdf_of_bytes(&[
        b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
        b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_vec(),
        b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 100 100] /Contents 4 0 R >>".to_vec(),
        stream,
    ]);
    let pages = inspect(&pdf, Some(0)).unwrap_or_else(|e| panic!("{e}"));
    assert!(pages[0].truncated && pages[0].paths.is_empty(), "{:?}", pages[0]);

    let content = "0 0 1 1 re f/LongName";
    let pdf = pdf_of_pages("[0 0 100 100]", "", &[content], &[]);
    let delimited = Limits { max_walked_bytes: 13, ..Limits::default() };
    let pages = inspect_with(&pdf, None, delimited).unwrap_or_else(|e| panic!("{e}"));
    assert!(pages[0].truncated && pages[0].paths.len() == 1, "{:?}", pages[0]);
}

/// A form drawn again is decoded once: its decode is charged once, its walk on every draw.
#[test]
fn a_form_drawn_again_is_decoded_once_and_walked_each_time() {
    let resources = "/Resources << /XObject << /F 5 0 R >> >>";
    let body = format!("{}0 0 10 10 re f", " ".repeat(1000));
    let form = format!("<< /Type /XObject /Subtype /Form /BBox [0 0 100 100] /Length {} >>\nstream\n{body}\nendstream", body.len());
    let draws = "/F Do /F Do /F Do";
    let pdf = pdf_of_pages("[0 0 100 100]", resources, &[draws], &[form]);
    let decoded = Limits { max_decoded_bytes: 1100, ..Limits::default() };
    let pages = inspect_with(&pdf, None, decoded).unwrap_or_else(|e| panic!("{e}"));
    assert!(!pages[0].truncated && pages[0].paths.len() == 3, "{:?}", pages[0]);
    let walked = Limits { max_walked_bytes: 2500, ..Limits::default() };
    let pages = inspect_with(&pdf, None, walked).unwrap_or_else(|e| panic!("{e}"));
    assert!(pages[0].truncated && pages[0].paths.len() < 3, "{:?}", pages[0]);
}

/// Content that fills the byte budget exactly is complete; one byte more is not.
#[test]
fn content_that_fits_the_byte_budget_exactly_is_complete() {
    let content = "0 0 10 10 re f";
    let pdf = pdf_of_pages("[0 0 100 100]", "", &[content], &[]);
    let exact = Limits { max_walked_bytes: content.len(), ..Limits::default() };
    let pages = inspect_with(&pdf, None, exact).unwrap_or_else(|e| panic!("{e}"));
    assert!(!pages[0].truncated && pages[0].paths.len() == 1, "{:?}", pages[0]);
    let short = Limits { max_walked_bytes: content.len() - 1, ..Limits::default() };
    let pages = inspect_with(&pdf, None, short).unwrap_or_else(|e| panic!("{e}"));
    assert!(pages[0].truncated, "{:?}", pages[0]);
}

/// A form whose Flate data is damaged is reported as not read, like the page's own content.
#[test]
fn a_form_that_does_not_decode_is_truncated() {
    let resources = "/Resources << /XObject << /F 5 0 R >> >>";
    let garbage = "not flate data";
    let form = format!(
        "<< /Type /XObject /Subtype /Form /BBox [0 0 100 100] /Filter /FlateDecode /Length {} >>\nstream\n{garbage}\nendstream",
        garbage.len()
    );
    let pdf = pdf_of_pages("[0 0 100 100]", resources, &["/F Do"], &[form]);
    let pages = inspect(&pdf, Some(0)).unwrap_or_else(|e| panic!("{e}"));
    assert!(pages[0].truncated, "{:?}", pages[0]);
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

#[test]
fn complete_page_and_form_filter_chains_do_not_mark_the_inspection_partial() {
    // Original fixture: apply two ASCIIHex filters to ordinary painting operators.
    fn hex(content: &str) -> String {
        use std::fmt::Write as _;
        let mut out = String::new();
        for byte in content.as_bytes() {
            write!(&mut out, "{byte:02X}").expect("write to String");
        }
        out.push('>');
        out
    }
    let page = hex(&hex("0 5 10 10 re f /F Do"));
    let form = hex(&hex("20 5 10 10 re f"));
    let pdf = pdf_of(&[
        "<< /Type /Catalog /Pages 2 0 R >>".into(),
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".into(),
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 100 100] /Resources << /XObject << /F 5 0 R >> >> /Contents 4 0 R >>".into(),
        format!("<< /Filter [/ASCIIHexDecode /ASCIIHexDecode] /Length {} >>\nstream\n{page}\nendstream", page.len()),
        format!(
            "<< /Type /XObject /Subtype /Form /BBox [0 0 100 100] /Filter [/ASCIIHexDecode /ASCIIHexDecode] /Length {} >>\nstream\n{form}\nendstream",
            form.len()
        ),
    ]);
    let pages = inspect(&pdf, Some(0)).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(pages[0].paths.len(), 2, "{:?}", pages[0]);
    assert!(!pages[0].truncated, "{:?}", pages[0]);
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

/// A one-page PDF (MediaBox 100 x 100) whose content draws form `/F`, a stream with `dict` entries
/// and the raw bytes `data`.
fn page_drawing_form(dict: &str, data: &[u8]) -> Vec<u8> {
    let mut form = format!("<< /Type /XObject /Subtype /Form /BBox [0 0 100 100] {dict} /Length {} >>\nstream\n", data.len()).into_bytes();
    form.extend_from_slice(data);
    form.extend_from_slice(b"\nendstream");
    pdf_of_bytes(&[
        b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
        b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_vec(),
        b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 100 100] /Resources << /XObject << /F 5 0 R >> >> /Contents 4 0 R >>".to_vec(),
        b"<< /Length 5 >>\nstream\n/F Do\nendstream".to_vec(),
        form,
    ])
}

/// `data` as a zlib stream of one stored Deflate block, marked final or not.
fn stored_zlib(data: &[u8], last: bool) -> Vec<u8> {
    let len = u16::try_from(data.len()).unwrap_or(u16::MAX);
    let mut out = vec![0x78, 0x01, u8::from(last)];
    out.extend_from_slice(&len.to_le_bytes());
    out.extend_from_slice(&(!len).to_le_bytes());
    out.extend_from_slice(data);
    let (mut a, mut b) = (1u32, 0u32);
    for &byte in data {
        a = (a + u32::from(byte)) % 65521;
        b = (b + a) % 65521;
    }
    out.extend_from_slice(&((b << 16) | a).to_be_bytes());
    out
}

/// `data` as LZW codes of one byte each (9 bits, most significant first), ending with the end
/// code or not.
fn lzw_literals(data: &[u8], end: bool) -> Vec<u8> {
    let codes: Vec<u16> = data.iter().map(|&b| u16::from(b)).chain(end.then_some(257)).collect();
    let mut bits = Vec::new();
    for c in codes {
        bits.extend((0..9).rev().map(|i| (c >> i) & 1 == 1));
    }
    bits.chunks(8).map(|byte| byte.iter().enumerate().fold(0u8, |acc, (i, &bit)| acc | (u8::from(bit) << (7 - i)))).collect()
}

/// A form whose Flate data stops before its final block, or whose LZW data has no end code, is
/// reported as not read; the same data ended properly is read whole.
#[test]
fn a_form_cut_before_its_end_is_truncated() {
    let ops = b"0 0 1 1 re f ";
    for (filter, whole, cut) in [
        ("/Filter /FlateDecode", stored_zlib(ops, true), stored_zlib(ops, false)),
        ("/Filter /LZWDecode", lzw_literals(ops, true), lzw_literals(ops, false)),
    ] {
        let pages = inspect(&page_drawing_form(filter, &whole), Some(0)).unwrap_or_else(|e| panic!("{e}"));
        assert!(!pages[0].truncated && pages[0].paths.len() == 1, "{filter} ended: {:?}", pages[0]);
        let pages = inspect(&page_drawing_form(filter, &cut), Some(0)).unwrap_or_else(|e| panic!("{e}"));
        assert!(pages[0].truncated, "{filter} cut: {:?}", pages[0]);
    }
}

/// A PNG predictor drops a partial last row, so content that ends in one is not read whole.
#[test]
fn a_predictor_row_left_partial_is_truncated() {
    let rows: Vec<u8> = b"0 0 1 1 re f ".iter().flat_map(|&b| [0, b]).collect();
    let params = "/Filter /FlateDecode /DecodeParms << /Predictor 12 /Columns 1 >>";
    let pages = inspect(&page_drawing_form(params, &stored_zlib(&rows, true)), Some(0)).unwrap_or_else(|e| panic!("{e}"));
    assert!(!pages[0].truncated && pages[0].paths.len() == 1, "{:?}", pages[0]);
    let partial = [rows.as_slice(), &[0]].concat();
    let pages = inspect(&page_drawing_form(params, &stored_zlib(&partial, true)), Some(0)).unwrap_or_else(|e| panic!("{e}"));
    assert!(pages[0].truncated, "{:?}", pages[0]);
}

/// `/Filter []` and `/Filter null` declare no filters: the content reads whole.
#[test]
fn an_empty_or_null_filter_entry_reads_the_content_whole() {
    for filter in ["[]", "null"] {
        let content = "0 0 10 10 re f";
        let pdf = pdf_of(&[
            "<< /Type /Catalog /Pages 2 0 R >>".into(),
            "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".into(),
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 100 100] /Resources << /XObject << /F 5 0 R >> >> /Contents 4 0 R >>".into(),
            format!("<< /Filter {filter} /Length {} >>\nstream\n{content} /F Do\nendstream", content.len() + 6),
            format!(
                "<< /Type /XObject /Subtype /Form /BBox [0 0 100 100] /Filter {filter} /Length {} >>\nstream\n{content}\nendstream",
                content.len()
            ),
        ]);
        let pages = inspect(&pdf, Some(0)).unwrap_or_else(|e| panic!("{e}"));
        assert!(!pages[0].truncated && pages[0].paths.len() == 2, "/Filter {filter}: {:?}", pages[0]);
    }
}

/// Filtered form content that fills the decode budget exactly is whole.
#[test]
fn a_form_that_fills_the_decode_budget_exactly_is_whole() {
    let hex: String = "0 0 1 1 re f".bytes().map(|b| format!("{b:02X}")).collect::<String>() + ">";
    let pdf = page_drawing_form("/Filter /ASCIIHexDecode", hex.as_bytes());
    let exact = Limits { max_decoded_bytes: 5 + 12, ..Limits::default() };
    let pages = inspect_with(&pdf, None, exact).unwrap_or_else(|e| panic!("{e}"));
    assert!(!pages[0].truncated && pages[0].paths.len() == 1, "{:?}", pages[0]);
}

#[test]
fn a_page_whose_contents_entry_is_null_is_blank_and_whole() {
    // A reference to an object the file doesn't have stands for null (ISO 32000-2 §7.3.10).
    for contents in ["null", "99 0 R"] {
        let pdf = pdf_of(&[
            "<< /Type /Catalog /Pages 2 0 R >>".into(),
            "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".into(),
            format!("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 100 100] /Contents {contents} >>"),
        ]);
        let pages = inspect(&pdf, Some(0)).unwrap_or_else(|e| panic!("{e}"));
        assert!(!pages[0].truncated, "/Contents {contents}: {:?}", pages[0]);
    }
}

/// A content stream the reader can't parse (one naming an external file with `/F`) and a chain with
/// an unknown filter, even one whose known filters could stream, are not read whole.
#[test]
fn content_the_reader_cannot_read_is_truncated() {
    let hex: String = "0 0 10 10 re f".bytes().map(|b| format!("{b:02X}")).collect::<String>() + ">";
    let short = pdf_of(&[
        "<< /Type /Catalog /Pages 2 0 R >>".into(),
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".into(),
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 100 100] /Contents 4 0 R >>".into(),
        format!("<< /F [/AHx] /Length {} >>\nstream\n{hex}\nendstream", hex.len()),
    ]);
    let pages = inspect(&short, Some(0)).unwrap_or_else(|e| panic!("{e}"));
    assert!(pages[0].truncated, "/F: {:?}", pages[0]);

    let data = stored_zlib(b"0 0 10 10 re f", true);
    let mut stream = format!("<< /Filter [/Unknown /FlateDecode] /Length {} >>\nstream\n", data.len()).into_bytes();
    stream.extend_from_slice(&data);
    stream.extend_from_slice(b"\nendstream");
    let unknown = pdf_of_bytes(&[
        b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
        b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_vec(),
        b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 100 100] /Contents 4 0 R >>".to_vec(),
        stream,
    ]);
    let pages = inspect(&unknown, Some(0)).unwrap_or_else(|e| panic!("{e}"));
    assert!(pages[0].truncated, "an unknown filter: {:?}", pages[0]);
}

/// `document` with the default limits, on bytes.
fn document(bytes: &[u8]) -> Document {
    document_with(bytes, Limits::default())
}

fn document_with(bytes: &[u8], limits: Limits) -> Document {
    let pdf = craft_pdf::open_slice(bytes, None).unwrap_or_else(|e| panic!("open: {e}"));
    craft_pdf::inspect::document(&pdf, limits)
}

fn inspect_one(pdf: &[u8]) -> PageContent {
    match inspect(pdf, Some(0)) {
        Ok(mut pages) if pages.len() == 1 => pages.remove(0),
        other => panic!("one page: {other:?}"),
    }
}

/// A figure tagged with an application's own structure type reads as a Figure with its alt text,
/// and the MCID it names is the one on the path it tags; artifact content carries no MCID.
#[test]
fn a_tagged_figure_has_its_alt_text_and_marks_its_path() {
    let content = "/Figure << /MCID 0 >> BDC 10 10 20 20 re f EMC /Artifact BMC 0 0 100 5 re f EMC \
                   /P << /MCID 1 >> BDC BT 1 0 0 1 20 150 Tm (a) Tj ET EMC";
    let pdf = pdf_of(&[
        "<< /Type /Catalog /Pages 2 0 R /MarkInfo << /Marked true >> /StructTreeRoot 5 0 R >>".into(),
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".into(),
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 100 200] /Contents 4 0 R /StructParents 0 >>".into(),
        format!("<< /Length {} >>\nstream\n{content}\nendstream", content.len()),
        "<< /Type /StructTreeRoot /K 6 0 R /RoleMap << /Picture /Figure >> >>".into(),
        "<< /Type /StructElem /S /Document /P 5 0 R /K [7 0 R 8 0 R] >>".into(),
        "<< /Type /StructElem /S /Picture /P 6 0 R /Pg 3 0 R /Alt (A red square) /K 0 >>".into(),
        "<< /Type /StructElem /S /P /P 6 0 R /K << /Type /MCR /Pg 3 0 R /MCID 1 >> >>".into(),
    ]);
    let doc = document(&pdf);
    assert!(doc.marked && !doc.truncated, "{doc:?}");
    let top = doc.structure.as_deref().unwrap_or_default();
    let [root] = top else { panic!("one top element: {doc:?}") };
    let [StructKid::Element(figure), StructKid::Element(para)] = root.kids.as_slice() else { panic!("two elements: {root:?}") };
    assert_eq!((figure.role.as_str(), figure.standard.as_deref()), ("Picture", Some("Figure")), "the RoleMap maps the type: {figure:?}");
    assert_eq!(figure.alt.as_deref(), Some("A red square"));
    let [StructKid::Content { page: Some(0), mcid, .. }] = figure.kids.as_slice() else { panic!("the figure marks content on the page: {figure:?}") };
    assert!(matches!(para.kids.as_slice(), [StructKid::Content { page: Some(0), mcid: 1, .. }]), "an MCR names its page and MCID: {para:?}");

    let page = inspect_one(&pdf);
    let tagged = page.paths.iter().find(|p| p.mcid == Some(*mcid)).unwrap_or_else(|| panic!("the figure's MCID is on a path: {page:?}"));
    assert!(!tagged.artifact, "{tagged:?}");
    assert!(page.paths.iter().any(|p| p.artifact && p.mcid.is_none()), "the artifact path: {page:?}");
    assert!(page.texts.iter().all(|t| t.mcid == Some(1) && !t.artifact), "the paragraph's text: {page:?}");
}

/// A GoTo link lands on the page its destination names, and a destination given by name resolves
/// through the file's name tree.
#[test]
fn links_resolve_their_destination_pages() {
    let pdf = pdf_of(&[
        "<< /Type /Catalog /Pages 2 0 R /Names << /Dests << /Names [(Intro) [4 0 R /Fit]] >> >> >>".into(),
        "<< /Type /Pages /Kids [3 0 R 4 0 R] /Count 2 >>".into(),
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 100 200] /Annots [5 0 R 6 0 R] >>".into(),
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 100 200] >>".into(),
        "<< /Type /Annot /Subtype /Link /Rect [10 150 60 170] /A << /S /GoTo /D [4 0 R /XYZ null null 2] >> >>".into(),
        "<< /Type /Annot /Subtype /Link /Rect [10 10 60 30] /Dest (Intro) >>".into(),
    ]);
    let page = inspect_one(&pdf);
    let [goto, named] = page.annotations.as_slice() else { panic!("two links: {page:?}") };
    let whole = [0.0, 0.0, page.size[0], page.size[1]];
    assert!(inside(goto.rect, whole) && goto.rect[1] < named.rect[1], "the higher link is nearer the top: {page:?}");
    let action = goto.action.as_ref().unwrap_or_else(|| panic!("{goto:?}"));
    let dest = action.dest.as_ref().unwrap_or_else(|| panic!("{action:?}"));
    assert_eq!((action.kind.as_str(), dest.page, dest.fit.as_deref()), ("GoTo", Some(1), Some("XYZ")), "{action:?}");
    assert!(dest.params.first() == Some(&None) && dest.params.get(2) == Some(&Some(2.0)), "null keeps the viewer's left: {dest:?}");
    let dest = named.dest.as_ref().unwrap_or_else(|| panic!("{named:?}"));
    assert_eq!((dest.name.as_deref(), dest.page), (Some("Intro"), Some(1)), "{dest:?}");

    let doc = document(&pdf);
    assert!(doc.structure.is_none() && doc.destinations.iter().any(|d| d.name == "Intro" && d.dest.page == Some(1)), "{doc:?}");
}

/// A button's release action and the actions chained after it, in order: it shows another
/// button by reference and turns on the layer that button is in, which is off when the file opens.
#[test]
fn a_next_chain_keeps_its_order_and_targets() {
    let chain = "/U << /S /Named /N /NextPage /Next [<< /S /Hide /T 6 0 R /H false >> \
                 << /S /SetOCGState /State [/ON 5 0 R] /Next << /S /URI /URI (https://example.com/) >> >>] >>";
    let pdf = pdf_of(&[
        "<< /Type /Catalog /Pages 2 0 R /OCProperties << /OCGs [5 0 R] /D << /OFF [5 0 R] >> >> >>".into(),
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".into(),
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 100 200] /Annots [4 0 R 6 0 R] >>".into(),
        format!("<< /Type /Annot /Subtype /Widget /T (A) /Rect [10 10 50 30] /AA << {chain} >> >>"),
        "<< /Type /OCG /Name (B layer) >>".into(),
        "<< /Type /Annot /Subtype /Widget /Parent 7 0 R /T (B) /Rect [10 50 50 70] /OC 5 0 R /F 2 >>".into(),
        "<< /T (form) /Kids [6 0 R] >>".into(),
    ]);
    let page = inspect_one(&pdf);
    let [a, b] = page.annotations.as_slice() else { panic!("two widgets: {page:?}") };
    assert_eq!((b.field.as_deref(), b.layers.as_slice()), (Some("form.B"), ["B layer".to_string()].as_slice()), "{b:?}");
    let [release] = a.events.as_slice() else { panic!("one event: {a:?}") };
    let first = &release.action;
    assert_eq!((release.event.as_str(), first.kind.as_str(), first.name.as_deref()), ("U", "Named", Some("NextPage")), "{first:?}");
    let [show, layer] = first.next.as_slice() else { panic!("two chained actions: {first:?}") };
    assert_eq!((show.kind.as_str(), show.hide), ("Hide", Some(false)), "{show:?}");
    let [target] = show.targets.as_slice() else { panic!("{show:?}") };
    assert!(target.object.is_some() && target.object == b.object && target.field == b.field, "the Hide names button B: {target:?} {b:?}");
    let [on] = layer.layer_states.as_slice() else { panic!("{layer:?}") };
    assert_eq!((on.state.as_str(), on.layers.as_slice()), ("ON", b.layers.as_slice()), "{layer:?}");
    assert!(matches!(layer.next.as_slice(), [uri] if uri.kind == "URI"), "the chain goes on after the layer: {layer:?}");

    let doc = document(&pdf);
    assert!(matches!(doc.layers.as_slice(), [l] if l.name == "B layer" && !l.visible), "{doc:?}");
}

/// An action whose `/Next` is itself ends the chain, as truncated, instead of looping.
#[test]
fn an_action_that_follows_itself_is_truncated() {
    let pdf = pdf_of(&[
        "<< /Type /Catalog /Pages 2 0 R >>".into(),
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".into(),
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 100 100] /Annots [4 0 R] >>".into(),
        "<< /Type /Annot /Subtype /Link /Rect [0 0 10 10] /A 5 0 R >>".into(),
        "<< /S /Named /N /NextPage /Next 5 0 R >>".into(),
    ]);
    let page = inspect_one(&pdf);
    let action = page.annotations.first().and_then(|a| a.action.as_ref()).unwrap_or_else(|| panic!("{page:?}"));
    assert!(page.truncated && action.next.is_empty(), "{page:?}");
}

#[test]
fn named_destinations_keep_their_pdf_object_kind_and_bytes() {
    // Original fixture: the two legacy name objects display as the same character, but their
    // bytes differ. The name tree can also use the same label without replacing either one.
    let pdf = pdf_of(&[
        "<< /Type /Catalog /Pages 2 0 R /Dests 6 0 R /Names << /Dests << /Names [<e9> [5 0 R /Fit]] >> >> >>".into(),
        "<< /Type /Pages /Kids [3 0 R 4 0 R 5 0 R] /Count 3 >>".into(),
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 100 200] /Annots [7 0 R 8 0 R 9 0 R] >>".into(),
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 100 200] >>".into(),
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 100 200] >>".into(),
        "<< /#E9 [3 0 R /Fit] /#C3#A9 [4 0 R /Fit] >>".into(),
        "<< /Subtype /Link /Rect [0 0 10 10] /Dest /#E9 >>".into(),
        "<< /Subtype /Link /Rect [0 10 10 20] /Dest /#C3#A9 >>".into(),
        "<< /Subtype /Link /Rect [0 20 10 30] /Dest <e9> >>".into(),
    ]);
    let page = inspect_one(&pdf);
    let pages: Vec<_> = page.annotations.iter().map(|a| a.dest.as_ref().and_then(|d| d.page)).collect();
    assert_eq!(pages, [Some(0), Some(1), Some(2)]);
    let doc = document(&pdf);
    assert_eq!(doc.destinations.len(), page.annotations.len(), "{doc:?}");
}

#[test]
fn form_local_paint_retains_the_stream_that_defines_its_mcid() {
    // The page and both forms use MCID 0, so only the stream tells their paint apart. The second
    // form also contains untagged paint inside a marked page draw, which keeps the page's MCID
    // rather than the form's identity.
    let page_content = "/One Do /P << /MCID 0 >> BDC /Two Do EMC";
    let one = "/Span << /MCID 0 >> BDC 0 0 10 10 re f EMC";
    let two = "/Span << /MCID 0 >> BDC 0 0 10 10 re f EMC 10 10 5 5 re f";
    let form = |content: &str| {
        format!("<< /Type /XObject /Subtype /Form /BBox [0 0 50 50] /Resources << >> /Length {} >>\nstream\n{content}\nendstream", content.len())
    };
    let pdf = pdf_of(&[
        "<< /Type /Catalog /Pages 2 0 R /StructTreeRoot 7 0 R >>".into(),
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".into(),
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 100 200] /Resources << /XObject << /One 5 0 R /Two 6 0 R >> >> /Contents 4 0 R >>".into(),
        format!("<< /Length {} >>\nstream\n{page_content}\nendstream", page_content.len()),
        form(one),
        form(two),
        "<< /Type /StructTreeRoot /K 8 0 R >>".into(),
        "<< /Type /StructElem /S /P /P 7 0 R /Pg 3 0 R /K [<< /Type /MCR /Stm 5 0 R /MCID 0 >> << /Type /MCR /Stm 6 0 R /MCID 0 >> 0] >>".into(),
    ]);
    let page = inspect_one(&pdf);
    let doc = document(&pdf);
    let tree = doc.structure.expect("the catalog has a structure tree");
    let geometry: Vec<_> = page.paths.iter().map(|p| (p.mcid, p.mcid_stream)).collect();
    let content: Vec<_> = tree[0]
        .kids
        .iter()
        .filter_map(|kid| match kid {
            StructKid::Content { mcid, stream, .. } => Some((Some(*mcid), *stream)),
            _ => None,
        })
        .collect();
    assert_eq!(geometry, content);
    assert_ne!(geometry[0].1, geometry[1].1, "equal MCIDs belong to different streams");
    assert!(geometry[2].1.is_none(), "the last paint inherits its MCID from the page");
}

/// A `/Next` list that names one action many times, whose own `/Next` names itself as often:
/// every reference looked at counts, the ones that close the loop too. A budget above the distinct
/// actions but below the references cuts the page before the next annotation's action, and with
/// the default limits the page's action cap ends a much larger such list.
#[test]
fn every_next_reference_counts_against_the_object_budget() {
    let chain = |refs: usize| {
        let many = "6 0 R ".repeat(refs);
        pdf_of(&[
            "<< /Type /Catalog /Pages 2 0 R >>".into(),
            "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".into(),
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 100 100] /Annots [4 0 R 5 0 R] >>".into(),
            format!("<< /Subtype /Link /Rect [0 0 10 10] /A << /S /Named /N /NextPage /Next [{many}] >> >>"),
            "<< /Subtype /Link /Rect [0 20 10 30] /A << /S /URI /URI (https://example.com/) >> >>".into(),
            format!("<< /S /Named /N /NextPage /Next [{many}] >>"),
        ])
    };
    let uri = |page: &PageContent| page.annotations.iter().any(|a| a.action.as_ref().is_some_and(|x| x.kind == "URI"));
    let refs = 50;
    let whole = inspect_one(&chain(refs));
    assert!(uri(&whole), "{whole:?}");
    // More than the distinct actions and their lists, far fewer than all their references.
    let page = inspect_with(&chain(refs), Some(0), Limits { max_objects: refs * 4, ..Limits::default() }).unwrap_or_else(|e| panic!("{e}")).remove(0);
    assert!(page.truncated && !uri(&page), "the shared references spend the budget: {page:?}");
    let large = inspect_one(&chain(2000));
    assert!(large.truncated && !uri(&large), "the page's action cap ends the walk");
}

/// Structure entries that name missing objects count against the object budget, so one array of
/// them shared by many elements can't multiply the work.
#[test]
fn a_shared_dangling_k_counts_against_the_object_budget() {
    let n = 500;
    let elements = "<< /S /P /K 5 0 R >> ".repeat(n);
    let pdf = pdf_of(&[
        "<< /Type /Catalog /Pages 2 0 R /StructTreeRoot 4 0 R >>".into(),
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".into(),
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 100 100] >>".into(),
        format!("<< /Type /StructTreeRoot /K [{elements}] >>"),
        format!("[{}]", "99 0 R ".repeat(n)),
    ]);
    let doc = document_with(&pdf, Limits { max_objects: n * 4, ..Limits::default() });
    let read = doc.structure.as_ref().map_or(0, Vec::len);
    assert!(doc.truncated && read < n, "{read} of {n} elements: {doc:?}");
}

/// A name tree whose nodes share one indirect `/Kids` array per level, two wide and 31 levels
/// deep, reads each array once: the whole tree fits a small object budget and its leaf resolves,
/// for the document and for a page that links to it.
#[test]
fn a_name_tree_sharing_its_kids_arrays_is_read_once() {
    let depth = 31;
    let mut objects = vec![
        "<< /Type /Catalog /Pages 2 0 R /Names << /Dests << /Kids 5 0 R >> >> >>".to_string(),
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".into(),
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 100 100] /Annots [4 0 R] >>".into(),
        "<< /Subtype /Link /Rect [0 0 10 10] /Dest (Leaf) >>".into(),
    ];
    for level in 1..depth {
        let node = format!("<< /Kids {} 0 R >>", 5 + level);
        objects.push(format!("[{node} {node}]"));
    }
    let leaf = "<< /Names [(Leaf) [3 0 R /Fit]] >>";
    objects.push(format!("[{leaf} {leaf}]"));
    let pdf = pdf_of(&objects);
    let limits = Limits { max_objects: 1000, ..Limits::default() };
    let doc = document_with(&pdf, limits);
    assert!(!doc.truncated && doc.destinations.iter().any(|d| d.name == "Leaf" && d.dest.page == Some(0)), "{doc:?}");
    let page = inspect_with(&pdf, Some(0), limits).unwrap_or_else(|e| panic!("{e}")).remove(0);
    let dest = page.annotations.first().and_then(|a| a.dest.as_ref());
    assert!(!page.truncated && dest.is_some_and(|d| d.page == Some(0)), "{page:?}");
}

/// Hide targets, membership dictionary groups and SetOCGState groups count against the object
/// budget: a budget below the objects one of them names lists fewer and cuts the page.
#[test]
fn action_targets_and_layer_groups_count_against_the_object_budget() {
    let n = 400;
    let widgets = "5 0 R ".repeat(n);
    let groups = "6 0 R ".repeat(n);
    // Each case's entry, and how many objects the annotation lists from it.
    type Listed = fn(&craft_pdf::inspect::Annotation) -> usize;
    let cases: [(&str, Listed); 3] = [
        ("/A << /S /Hide /T [WIDGETS] >>", |a| a.action.as_ref().map_or(0, |x| x.targets.len())),
        ("/OC << /Type /OCMD /OCGs [GROUPS] >>", |a| a.layers.len()),
        ("/A << /S /SetOCGState /State [/ON GROUPS] >>", |a| a.action.as_ref().and_then(|x| x.layer_states.first()).map_or(0, |s| s.layers.len())),
    ];
    let mut unbounded = Vec::new();
    for (entry, listed) in cases {
        let entry = entry.replace("WIDGETS", &widgets).replace("GROUPS", &groups);
        let pdf = pdf_of(&[
            "<< /Type /Catalog /Pages 2 0 R >>".into(),
            "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".into(),
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 100 100] /Annots [4 0 R] >>".into(),
            format!("<< /Subtype /Link /Rect [0 0 10 10] {entry} >>"),
            "<< /Subtype /Widget /T (w) /Rect [0 20 10 30] >>".into(),
            "<< /Type /OCG /Name (g) >>".into(),
        ]);
        let whole = inspect_one(&pdf);
        assert!(!whole.truncated && whole.annotations.first().map(listed) == Some(n), "{entry:.40}: {whole:?}");
        let page = inspect_with(&pdf, Some(0), Limits { max_objects: n / 2, ..Limits::default() }).unwrap_or_else(|e| panic!("{e}")).remove(0);
        let read = page.annotations.first().map_or(0, listed);
        if !page.truncated || read >= n {
            unbounded.push(format!("{entry:.40}: {read} of {n}"));
        }
    }
    assert!(unbounded.is_empty(), "{unbounded:#?}");
}

/// Once a string does not fit the text budget, no later string is read, even a short one.
#[test]
fn no_string_is_read_after_the_text_budget_runs_out() {
    let pdf = pdf_of(&[
        "<< /Type /Catalog /Pages 2 0 R /OCProperties << /OCGs [4 0 R 5 0 R] >> >>".into(),
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".into(),
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 100 100] >>".into(),
        format!("<< /Type /OCG /Name ({}) >>", "x".repeat(100)),
        "<< /Type /OCG /Name (B) >>".into(),
    ]);
    let doc = document_with(&pdf, Limits { max_text_bytes: 50, ..Limits::default() });
    assert!(doc.truncated && doc.layers.len() == 2 && doc.layers.iter().all(|l| l.name.is_empty()), "{doc:?}");
}

/// The names a structure type maps through count against the text budget.
#[test]
fn role_map_steps_count_against_the_text_budget() {
    let step = |i: usize| format!("/{}{i}", "Role".repeat(10));
    let map: String = (0..10).map(|i| format!("{} {}", step(i), if i == 9 { "/P".to_string() } else { step(i + 1) })).collect::<Vec<_>>().join(" ");
    let pdf = pdf_of(&[
        "<< /Type /Catalog /Pages 2 0 R /StructTreeRoot 4 0 R >>".into(),
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".into(),
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 100 100] >>".into(),
        format!("<< /Type /StructTreeRoot /RoleMap << {map} >> /K << /S {} >> >>", step(0)),
    ]);
    let whole = document(&pdf);
    assert!(!whole.truncated && whole.structure.as_deref().is_some_and(|s| s[0].standard.as_deref() == Some("P")), "{whole:?}");
    let doc = document_with(&pdf, Limits { max_text_bytes: 200, ..Limits::default() });
    assert!(doc.truncated, "{doc:?}");
}

/// A destination's fit is one of the names ISO 32000 defines, or none.
#[test]
fn a_destination_fit_outside_the_standard_names_is_none() {
    let pdf = pdf_of(&[
        "<< /Type /Catalog /Pages 2 0 R >>".into(),
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".into(),
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 100 100] /Annots [4 0 R 5 0 R] >>".into(),
        "<< /Subtype /Link /Rect [0 0 10 10] /Dest [3 0 R /FitBH 20] >>".into(),
        "<< /Subtype /Link /Rect [0 20 10 30] /Dest [3 0 R /Zoomed 20] >>".into(),
    ]);
    let page = inspect_one(&pdf);
    let fits: Vec<_> = page.annotations.iter().map(|a| a.dest.as_ref().map(|d| d.fit.clone())).collect();
    assert_eq!(fits, [Some(Some("FitBH".to_string())), Some(None)], "{page:?}");
}

/// A destination named with a name object resolves through a string of the same bytes when only
/// the name tree defines it, and the reverse; when both kinds define it, the exact kind wins.
#[test]
fn a_named_destination_falls_back_to_the_other_kind_with_the_same_bytes() {
    let pdf = pdf_of(&[
        "<< /Type /Catalog /Pages 2 0 R /Dests << /Both [4 0 R /Fit] /OnlyName [5 0 R /Fit] >> \
         /Names << /Dests << /Names [(Both) [6 0 R /Fit] (OnlyString) [6 0 R /Fit]] >> >> >>"
            .into(),
        "<< /Type /Pages /Kids [3 0 R 4 0 R 5 0 R 6 0 R] /Count 4 >>".into(),
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 100 100] /Annots [7 0 R 8 0 R 9 0 R 10 0 R] >>".into(),
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 100 100] >>".into(),
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 100 100] >>".into(),
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 100 100] >>".into(),
        "<< /Subtype /Link /Rect [0 0 10 10] /Dest (OnlyName) >>".into(),
        "<< /Subtype /Link /Rect [0 10 10 20] /Dest /OnlyString >>".into(),
        "<< /Subtype /Link /Rect [0 20 10 30] /Dest /Both >>".into(),
        "<< /Subtype /Link /Rect [0 30 10 40] /Dest (Both) >>".into(),
    ]);
    let page = inspect_one(&pdf);
    let pages: Vec<_> = page.annotations.iter().map(|a| a.dest.as_ref().and_then(|d| d.page)).collect();
    assert_eq!(pages, [Some(2), Some(3), Some(1), Some(3)], "{page:?}");
    let doc = document(&pdf);
    let both: Vec<_> = doc.destinations.iter().filter(|d| d.name == "Both").map(|d| (d.kind, d.dest.page)).collect();
    assert_eq!(both, [(DestinationNameKind::Name, Some(1)), (DestinationNameKind::String, Some(3))], "{doc:?}");
}

/// A one-page PDF: the catalog adds `catalog`, the page's annotations are objects 4 on, and the
/// `extra` objects follow them.
fn annotated(catalog: &str, annots: &[String], extra: &[String]) -> Vec<u8> {
    let list: Vec<String> = (0..annots.len()).map(|i| format!("{} 0 R", 4 + i)).collect();
    let mut objects = vec![
        format!("<< /Type /Catalog /Pages 2 0 R {catalog} >>"),
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_string(),
        format!("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 100 100] /Annots [{}] >>", list.join(" ")),
    ];
    objects.extend_from_slice(annots);
    objects.extend_from_slice(extra);
    pdf_of(&objects)
}

fn page_with(pdf: &[u8], limits: Limits) -> PageContent {
    inspect_with(pdf, Some(0), limits).unwrap_or_else(|e| panic!("{e}")).remove(0)
}

/// Each bound the reader keeps marks what it cuts as truncated and holds exactly at its limit,
/// a group or target it can't use leaves the rest listed, and names keep their bytes.
#[test]
fn bounds_mark_their_cut_and_names_keep_their_identity() {
    let mut failures = Vec::new();
    let mut check = |case: &str, ok: bool, detail: String| {
        if !ok {
            failures.push(format!("{case}: {detail:.300}"));
        }
    };
    let link = |entry: &str| format!("<< /Subtype /Link /Rect [0 0 10 10] {entry} >>");
    let group = |name: &str| format!("<< /Type /OCG /Name ({name}) >>");

    // A field hierarchy of 32 levels gives a name; one of 33 is cut and gives none.
    let field = |levels: usize| {
        let parents = (1..levels).fold(String::new(), |inner, _| format!("/Parent << /T (p) {inner} >>"));
        let page = page_with(&annotated("", &[format!("<< /Subtype /Widget /T (w) /Rect [0 0 10 10] {parents} >>")], &[]), Limits::default());
        (page.annotations.first().and_then(|a| a.field.clone()), page.truncated)
    };
    let (name, cut) = field(32);
    check("32 field levels", name.as_deref().is_some_and(|n| n.ends_with("p.w")) && !cut, format!("{name:?} {cut}"));
    let (name, cut) = field(33);
    check("33 field levels", name.is_none() && cut, format!("{name:?} {cut}"));

    // `/D /ON` and `/D /OFF` lists of 10,000 groups are read whole; one more is cut.
    for key in ["ON", "OFF"] {
        for (count, cut) in [(10_000, false), (10_001, true)] {
            let refs: String = (0..count).map(|i| format!("{} 0 R ", 100 + i)).collect();
            let doc = document(&annotated(&format!("/OCProperties << /OCGs [4 0 R] /D << /{key} [{refs}] >> >>"), &[], &[group("A")]));
            check(&format!("{count} groups in /{key}"), doc.truncated == cut && doc.layers.len() == 1, format!("{doc:?}"));
        }
    }

    // A membership dictionary's group that is no group leaves the groups after it listed.
    let page =
        page_with(&annotated("", &[link("/OC << /Type /OCMD /OCGs [5 0 R 42 99 0 R 6 0 R] >>")], &[group("A"), group("B")]), Limits::default());
    let layers = page.annotations.first().map(|a| a.layers.clone()).unwrap_or_default();
    check("membership groups", layers == ["A", "B"], format!("{layers:?}"));

    // A RoleMap chain of 32 steps reaches its standard type; one of 33 does not.
    let standard = |steps: usize| {
        let map: String = (0..steps).map(|i| if i + 1 == steps { format!("/R{i} /P ") } else { format!("/R{i} /R{} ", i + 1) }).collect();
        let doc = document(&annotated(&format!("/StructTreeRoot << /RoleMap << {map} >> /K << /S /R0 >> >>"), &[], &[]));
        doc.structure.and_then(|s| s.first().and_then(|e| e.standard.clone()))
    };
    let (reached, beyond) = (standard(32), standard(33));
    check("RoleMap steps", reached.as_deref() == Some("P") && beyond.is_none(), format!("32: {reached:?}, 33: {beyond:?}"));

    // A markup annotation's `/T` is its author: as a Hide target it gives no field name.
    let page = page_with(
        &annotated("", &[link("/A << /S /Hide /T 5 0 R >>")], &["<< /Subtype /Text /T (Author) /Rect [0 20 10 30] >>".into()]),
        Limits::default(),
    );
    let targets = page.annotations.first().and_then(|a| a.action.as_ref()).map(|x| x.targets.clone()).unwrap_or_default();
    check("markup Hide target", matches!(targets.as_slice(), [t] if t.object == Some(5) && t.field.is_none()), format!("{targets:?}"));

    // A page reads at most 10,000 actions: a `/Next` list as long is cut.
    let refs = "5 0 R ".repeat(10_000);
    let page = page_with(
        &annotated("", &[link(&format!("/A << /S /Named /N /NextPage /Next [{refs}] >>"))], &["<< /S /Named /N /NextPage >>".into()]),
        Limits::default(),
    );
    let next = page.annotations.first().and_then(|a| a.action.as_ref()).map_or(0, |x| x.next.len());
    check("action budget", page.truncated && next < 10_000, format!("{next} chained, truncated {}", page.truncated));

    // A string past the text budget is left out and cuts the page.
    let page =
        page_with(&annotated("", &[link(&format!("/Contents ({})", "x".repeat(100)))], &[]), Limits { max_text_bytes: 50, ..Limits::default() });
    let contents = page.annotations.first().map(|a| a.contents.clone());
    check("text budget", page.truncated && contents == Some(None), format!("{contents:?} truncated {}", page.truncated));

    // A name tree deeper than the reader follows cuts the named destinations, and every page.
    let tree = |levels: usize| {
        let nodes: Vec<String> = (0..levels)
            .map(|i| if i + 1 == levels { "<< /Names [(Deep) [3 0 R /Fit]] >>".to_string() } else { format!("<< /Kids [{} 0 R] >>", 6 + i) })
            .collect();
        annotated("/Names << /Dests 5 0 R >>", &[link("/Dest (Deep)")], &nodes)
    };
    for (levels, cut) in [(32, false), (33, true)] {
        let pdf = tree(levels);
        let (page, doc) = (page_with(&pdf, Limits::default()), document(&pdf));
        let resolved = page.annotations.first().and_then(|a| a.dest.as_ref()).is_some_and(|d| d.page == Some(0));
        check(&format!("{levels}-level name tree"), page.truncated == cut && doc.truncated == cut && resolved != cut, format!("{page:?}"));
    }

    // Two names that are not UTF-8 keep their own bytes, and so their own labels.
    let doc = document(&annotated("/Dests << /#E9 [3 0 R /Fit] /#E8 [3 0 R /Fit] >>", &[], &[]));
    let names: Vec<_> = doc.destinations.iter().map(|d| d.name.as_str()).collect();
    check("non-UTF-8 names", names.len() == 2 && names.first() != names.last(), format!("{names:?}"));

    assert!(failures.is_empty(), "{failures:#?}");
}

/// A string the text budget rejects drops what depends on it: a state command that does not
/// decode takes none of the groups after it, and a field name with a rejected part is none, for
/// a widget and for a Hide target.
#[test]
fn a_string_the_text_budget_rejects_drops_what_depends_on_it() {
    let mut failures = Vec::new();
    let mut check = |case: &str, ok: bool, detail: String| {
        if !ok {
            failures.push(format!("{case}: {detail:.300}"));
        }
    };
    let parent = "<< /T (Parent) >>";

    // "Link", "SetOCGState", "ON" and "A" fit; "OFF" does not, though "B" would.
    let pdf = annotated(
        "",
        &["<< /Subtype /Link /Rect [0 0 10 10] /A << /S /SetOCGState /State [/ON 5 0 R /OFF 6 0 R] >> >>".into()],
        &["<< /Type /OCG /Name (A) >>".into(), "<< /Type /OCG /Name (B) >>".into()],
    );
    let states = |page: &PageContent| -> Vec<(String, Vec<String>)> {
        let action = page.annotations.first().and_then(|a| a.action.as_ref());
        action.map(|x| x.layer_states.iter().map(|s| (s.state.clone(), s.layers.clone())).collect()).unwrap_or_default()
    };
    let whole = states(&inspect_one(&pdf));
    check("whole states", whole.len() == 2 && whole.iter().any(|(s, l)| s == "OFF" && l == &["B"]), format!("{whole:?}"));
    let page = page_with(&pdf, Limits { max_text_bytes: 20, ..Limits::default() });
    let cut = states(&page);
    let on_a = cut.iter().any(|(s, l)| s == "ON" && l == &["A"]);
    let b_elsewhere = cut.iter().any(|(s, l)| s != "OFF" && l.iter().any(|g| g == "B"));
    check("undecoded state", page.truncated && on_a && !b_elsewhere, format!("{cut:?} truncated {}", page.truncated));

    // "Widget" and "B" fit; "Parent" does not.
    let pdf = annotated("", &["<< /Subtype /Widget /T (B) /Parent 5 0 R /Rect [0 0 10 10] >>".into()], &[parent.into()]);
    let field = |page: &PageContent| page.annotations.first().and_then(|a| a.field.clone());
    let whole = field(&inspect_one(&pdf));
    let page = page_with(&pdf, Limits { max_text_bytes: 10, ..Limits::default() });
    let cut = field(&page);
    check("widget field", whole.as_deref() == Some("Parent.B") && cut.is_none() && page.truncated, format!("{whole:?} then {cut:?}"));

    // "Link", "Hide" and "B" fit; "Parent" does not.
    let pdf = annotated(
        "",
        &["<< /Subtype /Link /Rect [0 0 10 10] /A << /S /Hide /T 5 0 R >> >>".into()],
        &["<< /Subtype /Widget /T (B) /Parent 6 0 R /Rect [0 20 10 30] >>".into(), parent.into()],
    );
    let target = |page: &PageContent| {
        let action = page.annotations.first().and_then(|a| a.action.as_ref());
        action.and_then(|x| x.targets.first()).map(|t| (t.object, t.field.clone()))
    };
    let whole = target(&inspect_one(&pdf));
    let page = page_with(&pdf, Limits { max_text_bytes: 12, ..Limits::default() });
    let cut = target(&page);
    check(
        "Hide target field",
        whole == Some((Some(5), Some("Parent.B".into()))) && cut == Some((Some(5), None)) && page.truncated,
        format!("{whole:?} then {cut:?}"),
    );

    // "Link", "SetOCGState", "OFF", "C", "ON" and "A" fit; the second ON group's "BB" does not.
    let pdf = annotated(
        "",
        &["<< /Subtype /Link /Rect [0 0 10 10] /A << /S /SetOCGState /State [/OFF 7 0 R /ON 5 0 R 6 0 R] >> >>".into()],
        &["<< /Type /OCG /Name (A) >>".into(), "<< /Type /OCG /Name (BB) >>".into(), "<< /Type /OCG /Name (C) >>".into()],
    );
    let whole = states(&inspect_one(&pdf));
    let page = page_with(&pdf, Limits { max_text_bytes: 23, ..Limits::default() });
    let cut = states(&page);
    let off_c = vec![("OFF".to_string(), vec!["C".to_string()])];
    check("cut group name", whole.len() == 2 && cut == off_c && page.truncated, format!("{whole:?} then {cut:?}"));

    // "Link" and "Hide" fit; the target's "FieldName" does not.
    let pdf = annotated("", &["<< /Subtype /Link /Rect [0 0 10 10] /A << /S /Hide /T (FieldName) >> >>".into()], &[]);
    let whole = target(&inspect_one(&pdf));
    let page = page_with(&pdf, Limits { max_text_bytes: 12, ..Limits::default() });
    let cut = target(&page);
    check(
        "string Hide target",
        whole == Some((None, Some("FieldName".into()))) && cut.is_none() && page.truncated,
        format!("{whole:?} then {cut:?}"),
    );

    // "Sect" and "P" fit; the paragraph's title does not. The section keeps the role it was read with.
    let pdf = annotated(&format!("/StructTreeRoot << /K << /S /Sect /K << /S /P /T ({}) >> >> >>", "x".repeat(100)), &[], &[]);
    let doc = document_with(&pdf, Limits { max_text_bytes: 10, ..Limits::default() });
    let top = doc.structure.as_ref().and_then(|s| s.first()).map(|e| (e.role.clone(), e.standard.clone()));
    check("role before the subtree", doc.truncated && top == Some(("Sect".into(), Some("Sect".into()))), format!("{top:?}"));

    assert!(failures.is_empty(), "{failures:#?}");
}

/// An annotation's `/AA` walk stops once a budget is spent and reads no key after: an annotation
/// listed past the page's action budget, and one whose walk runs past the object budget, leave
/// the text budget to the strings read after it.
#[test]
fn an_additional_actions_walk_reads_nothing_once_a_budget_is_spent() {
    let keys: String = (0..100).map(|i| format!("/A{i} 1 ")).collect();
    let annot = format!("<< /Subtype /Link /Rect [0 0 10 10] /Contents (c) /AA << {keys}>> >>");
    let mut failures = Vec::new();

    // 150 listings of 100 entries each pass the 10,000 actions a page reads; the text budget holds
    // the keys of 100 walks, not of 150.
    let listed = 150;
    let mut objects = vec![
        "<< /Type /Catalog /Pages 2 0 R >>".to_string(),
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".into(),
        format!("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 100 100] /Annots [{}] >>", "4 0 R ".repeat(listed)),
    ];
    objects.push(annot.clone());
    let page = page_with(&pdf_of(&objects), Limits { max_text_bytes: 35_000, ..Limits::default() });
    let read = page.annotations.iter().filter(|a| a.contents.as_deref() == Some("c")).count();
    if !page.truncated || page.annotations.len() != listed || read != listed {
        failures.push(format!("action budget: {read} of {} listings read their contents, truncated {}", page.annotations.len(), page.truncated));
    }

    // An object budget of 50 ends the walk early; the text budget doesn't hold all 100 keys.
    let page = page_with(&annotated("", &[annot], &[]), Limits { max_objects: 50, max_text_bytes: 155, ..Limits::default() });
    let contents = page.annotations.first().map(|a| a.contents.clone());
    if !page.truncated || contents != Some(Some("c".into())) {
        failures.push(format!("object budget: contents {contents:?}, truncated {}", page.truncated));
    }

    assert!(failures.is_empty(), "{failures:#?}");
}
