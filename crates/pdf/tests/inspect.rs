//! `inspect`: what a page paints, read back from hand-written content streams.
#![cfg(feature = "read")]
use craft_pdf::inspect::{Error, Limits, PageContent, PageRect};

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
