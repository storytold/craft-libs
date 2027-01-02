//! Text the renderer leaves out is reported as `InterpreterWarning::UnsupportedFont`, and glyph
//! procedures skipped for a limit as `ContentTruncated`. Text that is drawn, even with a stand-in
//! font, and text that is left out on purpose (mode 3, hidden content, spaces) stays silent.

use super::omitted_pictures::{draw, draw_with, file, has, stream};
use craft_pdf::interpret::InterpreterWarning;
use craft_pdf::{
    open_slice,
    raster::{self, Diagnostics, Options, RenderCache},
};
use std::sync::Arc;

/// What rendering the page of `bytes` twice with one cache reported; both draws must agree.
fn diagnostics(bytes: &[u8]) -> Diagnostics {
    let pdf = open_slice(bytes, None).unwrap();
    let cache = RenderCache::new();
    let mut runs = (0..2).map(|_| raster::render(&pdf.pages()[0], &cache, &Default::default(), &Options::default()).unwrap().diagnostics);
    let first = runs.next().unwrap();
    assert_eq!(runs.next().unwrap(), first, "the second draw reports what the first did");
    first
}

const RES: &str = "/Font << /F1 10 0 R >> /Properties << /Hid 9 0 R >>";
const HELVETICA: &str = "10 0 obj << /Type /Font /Subtype /Type1 /BaseFont /Helvetica /Encoding /WinAnsiEncoding >> endobj\n";

/// A page that shows `text` (a PDF string) in font `/F1`, after `before`.
fn shown(font_object: &str, before: &str, text: &str) -> Diagnostics {
    diagnostics(&file(RES, &format!("BT {before} /F1 2 Tf 0 0 Td {text} Tj ET"), "", font_object))
}

fn silent(d: Diagnostics) {
    assert!(!d.unsupported_font && !d.content_truncated, "{d:?}");
}

#[test]
fn a_standard_font_drawn_with_its_stand_in_is_silent() {
    silent(shown(HELVETICA, "", "(Hi \\351)"));
}

#[test]
fn a_missing_font_resource_is_drawn_in_helvetica_and_is_silent() {
    silent(diagnostics(&file("", "BT /Nope 2 Tf 0 0 Td (Hi) Tj ET", "", "")));
    silent(diagnostics(&file("", "BT 0 0 Td (Hi) Tj ET", "", "")));
}

#[test]
fn non_ascii_text_in_the_fallback_font_is_reported() {
    let d = diagnostics(&file("", "BT /Nope 2 Tf 0 0 Td (\\351) Tj ET", "", ""));
    assert!(d.unsupported_font, "{d:?}");
    let d = diagnostics(&file("", "BT 0 0 Td <E9> Tj ET", "", ""));
    assert!(d.unsupported_font, "{d:?}");
}

#[test]
fn a_no_break_space_in_the_fallback_font_is_silent() {
    silent(diagnostics(&file("", "BT /Nope 2 Tf 0 0 Td (\\240) Tj ET", "", "")));
}

#[test]
fn invisible_and_hidden_text_is_silent() {
    silent(diagnostics(&file("", "BT 3 Tr /Nope 2 Tf 0 0 Td (\\351) Tj ET", "", "")));
    silent(diagnostics(&file(RES, "/OC /Hid BDC BT /Nope 2 Tf 0 0 Td (\\351) Tj ET EMC", "", "")));
}

const CID_NO_DESCENDANT: &str = "10 0 obj << /Type /Font /Subtype /Type0 /BaseFont /Gone /Encoding /Identity-H >> endobj\n";

#[test]
fn a_composite_font_that_cannot_be_read_is_reported() {
    let d = shown(CID_NO_DESCENDANT, "", "<00410042>");
    assert!(d.unsupported_font, "{d:?}");
}

#[test]
fn an_unreadable_composite_font_shows_nothing_to_report_when_invisible_hidden_or_blank() {
    silent(shown(CID_NO_DESCENDANT, "3 Tr", "<00410042>"));
    silent(shown(CID_NO_DESCENDANT, "", "<0020>"));
    silent(diagnostics(&file(RES, "/OC /Hid BDC BT /F1 2 Tf 0 0 Td <00410042> Tj ET EMC", "", CID_NO_DESCENDANT)));
}

#[test]
fn an_unreadable_composite_font_reports_any_code_that_is_not_a_known_blank() {
    // Small codes are glyphs of the font, not controls: only 0, 0x20 and 0xA0 are known blanks.
    for text in ["<00010002>", "<0012001F>", "<0003>", "<41>", "<00200003>"] {
        let d = shown(CID_NO_DESCENDANT, "", text);
        assert!(d.unsupported_font, "{text}: {d:?}");
    }
    for text in ["<0020>", "<00000020>", "<002000A0>", "<>"] {
        silent(shown(CID_NO_DESCENDANT, "", text));
    }
}

/// A Type 3 font whose `/a` has the procedure `proc` (none when `None`), and whose `/space` has none.
fn type3(proc: Option<&str>, font_resources: &str) -> String {
    let procs = if proc.is_some() { "/a 11 0 R" } else { "" };
    let font = format!(
        "10 0 obj << /Type /Font /Subtype /Type3 /FontBBox [0 0 1 1] /FontMatrix [1 0 0 1 0 0] /CharProcs << {procs} >> \
         /Encoding << /Type /Encoding /Differences [32 /space 97 /a] >> /FirstChar 32 /LastChar 97 /Widths [{}] {font_resources} >> endobj\n",
        vec!["1"; 66].join(" ")
    );
    font + &proc.map(|p| stream(11, font_resources, p)).unwrap_or_default()
}

const SQUARE: &str = "1 0 d0 0 0 1 1 re f";

#[test]
fn a_type3_glyph_with_its_procedure_is_silent() {
    silent(shown(&type3(Some(SQUARE), ""), "", "(a a)"));
}

#[test]
fn a_type3_glyph_with_no_procedure_is_reported() {
    let d = shown(&type3(None, ""), "", "(a)");
    assert!(d.unsupported_font, "{d:?}");
}

#[test]
fn a_type3_space_with_no_procedure_is_silent() {
    silent(shown(&type3(Some(SQUARE), ""), "", "( )"));
}

#[test]
fn a_type3_glyph_with_no_procedure_in_invisible_or_hidden_text_is_silent() {
    silent(shown(&type3(None, ""), "3 Tr", "(a)"));
    silent(diagnostics(&file(RES, "/OC /Hid BDC BT /F1 2 Tf 0 0 Td (a) Tj ET EMC", "", &type3(None, ""))));
}

#[test]
fn type3_glyphs_that_show_themselves_are_reported_as_cut() {
    // Walked by the interpreter alone: each glyph shows the next one, past the nesting limit.
    let again = "1 0 d0 BT /F1 1 Tf (a) Tj ET";
    let resources = "/Resources << /Font << /F1 12 0 R >> >>";
    let font = type3(Some(again), resources);
    let second = font.lines().next().unwrap().replacen("10 0 obj", "12 0 obj", 1) + "\n";
    let bytes = file(RES, "BT /F1 2 Tf 0 0 Td (a) Tj ET", "", &(font + &second));
    for (i, run) in draw(&bytes, 2).iter().enumerate() {
        assert!(has(run, InterpreterWarning::ContentTruncated), "draw {i}: {:?}", run.warnings);
    }
}

/// An encoding that sends code 65 to a glyph name the standard font does not have.
const NO_SUCH_GLYPH: &str =
    "10 0 obj << /Type /Font /Subtype /Type1 /BaseFont /Helvetica /Encoding << /Type /Encoding /Differences [65 /nosuchglyphname] >> >> endobj\n";

#[test]
fn a_glyph_with_no_outline_is_reported_unless_it_is_a_space() {
    let d = shown(NO_SUCH_GLYPH, "", "(A)");
    assert!(d.unsupported_font, "{d:?}");
    silent(shown(NO_SUCH_GLYPH, "", "(B )"));
    silent(shown(NO_SUCH_GLYPH, "3 Tr", "(A)"));
}

#[test]
fn text_shown_with_no_font_selected_is_drawn_in_helvetica_and_is_silent() {
    let page = |content: &str| diagnostics(&file(RES, content, "", HELVETICA));
    silent(page("BT 0 0 Td (Hi) Tj ET"));
    silent(page("BT 0 0 Td [(Hi) 20 (there)] TJ ET"));
}

/// A font that sends code 65 to a glyph the standard font lacks (no outline) and whose `ToUnicode`
/// reads it as `unicode` (four hex digits).
fn no_outline_reading_as(unicode: &str) -> String {
    let cmap = format!(
        "/CIDInit /ProcSet findresource begin 12 dict begin begincmap /CMapName /X def /CMapType 2 def \
         1 begincodespacerange <00> <FF> endcodespacerange 1 beginbfchar <41> <{unicode}> endbfchar endcmap end end"
    );
    "10 0 obj << /Type /Font /Subtype /Type1 /BaseFont /Helvetica /ToUnicode 11 0 R \
     /Encoding << /Type /Encoding /Differences [65 /nosuchglyphname] >> >> endobj\n"
        .to_string()
        + &stream(11, "", &cmap)
}

#[test]
fn a_glyph_with_no_outline_that_reads_as_a_blank_character_is_silent() {
    for blank in ["F020", "F0A0", "2800", "034F", "115F", "3164", "180E", "202A", "2061", "2066", "FE0F", "FFFC"] {
        silent(shown(&no_outline_reading_as(blank), "", "(A)"));
    }
    let d = shown(&no_outline_reading_as("0041"), "", "(A)");
    assert!(d.unsupported_font, "{d:?}");
}

#[test]
fn a_glyph_with_no_outline_that_the_encoding_names_as_nothing_is_silent() {
    for name in [".notdef", "NULL", "CR", "nonmarkingreturn"] {
        let font = format!(
            "10 0 obj << /Type /Font /Subtype /Type1 /BaseFont /Helvetica /Encoding << /Type /Encoding /Differences [65 /{name}] >> >> endobj\n"
        );
        silent(shown(&font, "", "(A)"));
    }
}

#[test]
fn text_that_only_clips_is_silent_and_text_that_paints_and_clips_is_reported() {
    silent(diagnostics(&file("", "BT 7 Tr /Nope 2 Tf 0 0 Td (\\351) Tj ET", "", "")));
    silent(shown(CID_NO_DESCENDANT, "7 Tr", "<00410042>"));
    let d = diagnostics(&file("", "BT 4 Tr /Nope 2 Tf 0 0 Td (\\351) Tj ET", "", ""));
    assert!(d.unsupported_font, "{d:?}");
    let d = shown(CID_NO_DESCENDANT, "4 Tr", "<00410042>");
    assert!(d.unsupported_font, "{d:?}");
}

/// A Type 3 font with no procedures whose `/Encoding` gives code 97 `name` (and nothing for 98).
fn type3_encoding(name: &str) -> String {
    format!(
        "10 0 obj << /Type /Font /Subtype /Type3 /FontBBox [0 0 1 1] /FontMatrix [1 0 0 1 0 0] /CharProcs << >> \
         /Encoding << /Type /Encoding /Differences [97 /{name}] >> /FirstChar 97 /LastChar 98 /Widths [1 1] >> endobj\n"
    )
}

#[test]
fn a_type3_code_that_the_encoding_names_as_nothing_is_silent() {
    silent(shown(&type3_encoding(".notdef"), "", "(a)"));
    silent(shown(&type3_encoding("a"), "", "(b)"));
    let d = shown(&type3_encoding("a"), "", "(a)");
    assert!(d.unsupported_font, "{d:?}");
}

#[test]
fn a_blank_in_the_fallback_font_is_silent_and_any_character_beside_it_is_reported() {
    let page = |text: &str| diagnostics(&file("", &format!("BT /Nope 2 Tf 0 0 Td {text} Tj ET"), "", ""));
    silent(page("(\\240)"));
    silent(page("(\\240 \\240\\t)"));
    silent(page("<A0A0>"));
    // With no font selected at all.
    silent(diagnostics(&file("", "BT 0 0 Td (\\240) Tj ET", "", "")));
    for text in ["(A\\240)", "(\\240A)", "(\\240 \\351)", "<A041>"] {
        let d = page(text);
        assert!(d.unsupported_font, "{text}: {d:?}");
    }
}

/// A font of `subtype` that is drawn with the standard stand-in, sends code 65 to the glyph `name`
/// and reads it as `A`.
fn standard_naming(subtype: &str, name: &str) -> String {
    let cmap = "/CIDInit /ProcSet findresource begin 12 dict begin begincmap /CMapName /X def /CMapType 2 def \
                1 begincodespacerange <00> <FF> endcodespacerange 1 beginbfchar <41> <0041> endbfchar endcmap end end";
    format!(
        "10 0 obj << /Type /Font /Subtype /{subtype} /BaseFont /Helvetica /ToUnicode 11 0 R \
         /Encoding << /Type /Encoding /Differences [65 /{name}] >> >> endobj\n"
    ) + &stream(11, "", cmap)
}

#[test]
fn a_glyph_the_encoding_names_as_nothing_is_silent_in_a_standard_true_type_font_too() {
    for subtype in ["Type1", "TrueType"] {
        for name in [".notdef", "NULL", "CR", "nonmarkingreturn"] {
            let d = shown(&standard_naming(subtype, name), "", "(A)");
            assert!(!d.unsupported_font && !d.content_truncated, "{subtype} /{name}: {d:?}");
        }
        let d = shown(&standard_naming(subtype, "nosuchglyphname"), "", "(A)");
        assert!(d.unsupported_font, "{subtype}: {d:?}");
        // Named a space and given no reading of its own, it is a space.
        let plain = format!(
            "10 0 obj << /Type /Font /Subtype /{subtype} /BaseFont /Helvetica /Encoding << /Type /Encoding /Differences [65 /space] >> >> endobj\n"
        );
        silent(shown(&plain, "", "(A)"));
    }
}

/// Whether each of two draws of `content` over `font_object` reports the text as not drawn, when no
/// stand-in font can be loaded.
fn reported_without_stand_in(font_object: &str, resources: &str, content: &str) -> bool {
    let bytes = file(resources, content, "", font_object);
    let runs = draw_with(&bytes, 2, false, |settings| settings.font_resolver = Arc::new(|_| None));
    let reported: Vec<bool> = runs.iter().map(|run| has(run, InterpreterWarning::UnsupportedFont)).collect();
    assert_eq!(reported[0], reported[1], "the second draw reports what the first did");
    reported[0]
}

fn without_stand_in(font_object: &str, text: &str) -> bool {
    reported_without_stand_in(font_object, RES, &format!("BT /F1 2 Tf 0 0 Td {text} Tj ET"))
}

#[test]
fn a_composite_font_keeps_its_codes_when_no_stand_in_loads() {
    // Small codes are glyphs of the font: the two bytes are one code, not two controls.
    for text in ["<0001>", "<00010002>", "<0012001F>", "<41>", "<00200003>"] {
        assert!(without_stand_in(CID_NO_DESCENDANT, text), "{text}");
    }
    for text in ["<0020>", "<0000>", "<00A0>", "<00000020>", "<>"] {
        assert!(!without_stand_in(CID_NO_DESCENDANT, text), "{text}");
    }
}

#[test]
fn an_unreadable_composite_font_is_reported_from_every_way_of_showing_text_and_setting_the_font() {
    let gs = "/ExtGState << /G1 << /Font [10 0 R 2] >> >>";
    let res = format!("{RES} {gs}");
    let shown = |before: &str, show: &str| reported_without_stand_in(CID_NO_DESCENDANT, &res, &format!("BT {before} 0 0 Td {show} ET"));
    assert!(shown("/F1 2 Tf", "[<0001> 5] TJ"));
    assert!(shown("/G1 gs", "<0001> Tj"));
    assert!(!shown("/F1 2 Tf 3 Tr", "<0001> Tj"));
    // A font set inside a saved state is not the font after it is restored.
    assert!(!shown("q /F1 2 Tf Q", "<0001> Tj"));
    // Nor is it the font after another one is selected, named or not.
    assert!(!shown("/F1 2 Tf /Nothing 2 Tf", "<0001> Tj"));
}
