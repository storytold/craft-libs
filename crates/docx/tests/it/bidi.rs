//! Right-to-left and complex-script OOXML: `w:bidi` paragraphs, `w:rtl` / `w:cs` runs, the
//! complex-script font, size, bold and italic, and the bidi language. Fixtures are hand-written
//! from ECMA-376 Part 1 §17.3.1.6 (bidi), §17.3.2 (run properties).

use std::io::{Read, Write};

use craft_wordmodel::props::{Align, CharProps, ParaProps};
use craft_wordmodel::{Document, Paragraph, para_block};

fn zip(entries: &[(&str, &[u8])]) -> Vec<u8> {
    let mut zw = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    for (name, bytes) in entries {
        zw.start_file(*name, zip::write::SimpleFileOptions::default()).unwrap();
        zw.write_all(bytes).unwrap();
    }
    zw.finish().unwrap().into_inner()
}

/// A package whose body is `body`.
fn docx(body: &str) -> Vec<u8> {
    let root = r#"<?xml version="1.0" encoding="UTF-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/></Relationships>"#;
    let doc = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body>{body}</w:body></w:document>"#
    );
    zip(&[("_rels/.rels", root.as_bytes()), ("word/document.xml", doc.as_bytes())])
}

fn paras(d: &Document) -> Vec<&Paragraph> {
    d.body.iter().filter_map(|b| b.as_para()).collect()
}

/// `word/document.xml` of a written package.
fn document_xml(bytes: &[u8]) -> String {
    let mut z = zip::ZipArchive::new(std::io::Cursor::new(bytes)).unwrap();
    let mut s = String::new();
    z.by_name("word/document.xml").unwrap().read_to_string(&mut s).unwrap();
    s
}

/// Persian text with a ZWNJ (نیم‌فاصله), Persian digits, Latin and punctuation.
const FA: &str = "می‌خواهم نسخهٔ ۲٫۵ از WordCraft را (امروز) نصب کنم.";

fn persian_run() -> CharProps {
    CharProps {
        rtl: Some(true),
        font_cs: Some("B Nazanin".into()),
        size_cs: Some(14.0),
        bold_cs: Some(true),
        italic_cs: Some(false),
        lang_bidi: Some("fa-IR".into()),
        ..Default::default()
    }
}

#[test]
fn persian_paragraph_round_trips() {
    let mut rtl = Paragraph::with_text(FA, persian_run());
    rtl.props = ParaProps { bidi: Some(true), align: Some(Align::Justify), ..Default::default() };
    let ltr = Paragraph::with_text("English with فارسی inside", CharProps { cs: Some(true), ..Default::default() });
    let mut d = Document::new();
    d.body = vec![para_block(rtl.clone()), para_block(ltr.clone())];
    let bytes = craft_docx::write(&d).unwrap();
    let r = craft_docx::read(&bytes).unwrap();
    let ps = paras(&r);
    assert_eq!(ps[0].text, FA, "Persian text, ZWNJ and digits survive byte for byte");
    assert_eq!(ps[0].props.bidi, Some(true));
    assert_eq!(ps[0].props.align, Some(Align::Justify));
    assert_eq!(ps[0].runs[0].props, persian_run());
    assert_eq!(ps[1].text, ltr.text);
    assert_eq!(ps[1].props.bidi, None);
    assert_eq!(ps[1].runs[0].props.cs, Some(true));
}

#[test]
fn bidi_markup_is_written_in_schema_order() {
    let mut p =
        Paragraph::with_text(FA, CharProps { bold: Some(true), italic: Some(true), size: Some(12.0), font: Some("Arial".into()), ..persian_run() });
    p.props.bidi = Some(true);
    let mut d = Document::new();
    d.body = vec![para_block(p)];
    let xml = document_xml(&craft_docx::write(&d).unwrap());
    assert!(xml.contains("<w:bidi/>"), "paragraph direction: {xml}");
    assert!(xml.contains(r#"w:cs="B Nazanin""#), "complex-script font");
    assert!(xml.contains(r#"<w:szCs w:val="28"/>"#), "complex-script size in half points");
    assert!(xml.contains(r#"w:bidi="fa-IR""#), "bidi language");
    // CT_RPr is a sequence: b, bCs, i, iCs … sz, szCs … rtl, cs, lang.
    let pos = |t: &str| xml.find(t).unwrap_or_else(|| panic!("{t} missing: {xml}"));
    assert!(pos("<w:rFonts") < pos("<w:b/>"));
    assert!(pos("<w:b/>") < pos("<w:bCs/>") && pos("<w:bCs/>") < pos("<w:i/>"));
    assert!(pos("<w:i/>") < pos(r#"<w:iCs w:val="0"/>"#));
    assert!(pos(r#"<w:sz w:val="24"/>"#) < pos("<w:szCs"));
    assert!(pos("<w:rtl/>") < pos("<w:lang"));
}

#[test]
fn reads_word_style_bidi_markup() {
    // What a right-to-left paragraph looks like in a Word document: w:bidi, logical
    // alignment and indents (left = start), runs with w:rtl and the complex-script values.
    let body = r#"
<w:p>
  <w:pPr><w:bidi/><w:ind w:left="720" w:right="0"/><w:jc w:val="left"/></w:pPr>
  <w:r><w:rPr><w:rFonts w:ascii="Times New Roman" w:hAnsi="Times New Roman" w:cs="B Lotus"/><w:b/><w:bCs/><w:sz w:val="24"/><w:szCs w:val="32"/><w:rtl/><w:lang w:val="en-US" w:bidi="fa-IR"/></w:rPr><w:t>سلام دنیا</w:t></w:r>
  <w:r><w:rPr><w:rtl/></w:rPr><w:t xml:space="preserve"> </w:t></w:r>
  <w:r><w:t>Word 2025</w:t></w:r>
</w:p>
<w:p><w:pPr><w:bidi w:val="0"/></w:pPr><w:r><w:rPr><w:cs/><w:iCs/></w:rPr><w:t>x</w:t></w:r></w:p>"#;
    let d = craft_docx::read(&docx(body)).unwrap();
    let ps = paras(&d);
    assert_eq!(ps[0].text, "سلام دنیا Word 2025");
    assert_eq!(ps[0].props.bidi, Some(true));
    assert_eq!(ps[0].props.indent_left, Some(36.0), "w:left is the start indent");
    assert_eq!(ps[0].props.align, Some(Align::Left), "jc=left is the start edge");
    let fa = &ps[0].runs[0].props;
    assert_eq!(fa.font.as_deref(), Some("Times New Roman"));
    assert_eq!(fa.font_cs.as_deref(), Some("B Lotus"));
    assert_eq!((fa.size, fa.size_cs), (Some(12.0), Some(16.0)));
    // Both explicit values survive, even when they happen to be equal.
    assert_eq!((fa.bold, fa.bold_cs, fa.rtl), (Some(true), Some(true), Some(true)));
    assert_eq!((fa.lang.as_deref(), fa.lang_bidi.as_deref()), (Some("en-US"), Some("fa-IR")));
    assert_eq!(ps[1].props.bidi, Some(false));
    let x = &ps[1].runs[0].props;
    assert_eq!((x.cs, x.italic_cs, x.italic), (Some(true), Some(true), None));
    // The resolved complex-script formatting is what Persian characters are drawn with.
    let rc = d.styles.resolve_char(None, fa);
    let cs = rc.complex();
    assert_eq!((cs.font.as_str(), cs.size, cs.bold), ("B Lotus", 16.0, true));
    assert!(rc.uses_complex('س') && rc.uses_complex('W'), "every character of an rtl run is complex script");
}

#[test]
fn hostile_bidi_markup_is_bounded() {
    let long = "x".repeat(10_000);
    let body = format!(
        r#"<w:p><w:pPr><w:bidi w:val="banana"/></w:pPr><w:r><w:rPr><w:rFonts w:cs="{long}"/><w:szCs w:val="-5"/><w:szCs w:val="99999999"/><w:lang w:bidi="{long}"/><w:rtl w:val="maybe"/></w:rPr><w:t>ok</w:t></w:r></w:p>"#
    );
    let d = craft_docx::read(&docx(&body)).unwrap();
    let c = &paras(&d)[0].runs[0].props;
    assert_eq!(c.font_cs, None, "absurd font names are dropped");
    assert_eq!(c.lang_bidi, None);
    assert!(c.size_cs.is_none_or(|s| (1.0..=1638.0).contains(&s)));
}

/// Right-to-left tables (`w:tblPr/w:bidiVisual`, ECMA-376 Part 1 §17.4.1) and sections
/// (`w:sectPr/w:bidi`, §17.6.1) read, write in schema order and round-trip (#362).
#[test]
fn rtl_tables_and_sections_round_trip() {
    let body = r#"
<w:tbl>
  <w:tblPr><w:bidiVisual/><w:tblW w:w="0" w:type="auto"/><w:tblInd w:w="360" w:type="dxa"/></w:tblPr>
  <w:tblGrid><w:gridCol w:w="2000"/><w:gridCol w:w="2000"/></w:tblGrid>
  <w:tr><w:tc><w:p><w:r><w:t>اول</w:t></w:r></w:p></w:tc><w:tc><w:p><w:r><w:t>دوم</w:t></w:r></w:p></w:tc></w:tr>
</w:tbl>
<w:tbl>
  <w:tblPr><w:bidiVisual w:val="0"/></w:tblPr>
  <w:tblGrid><w:gridCol w:w="2000"/></w:tblGrid>
  <w:tr><w:tc><w:p/></w:tc></w:tr>
</w:tbl>
<w:p/>
<w:sectPr><w:cols w:num="2" w:space="720"/><w:bidi/></w:sectPr>"#;
    let d = craft_docx::read(&docx(body)).unwrap();
    let tables: Vec<&craft_wordmodel::Table> = d.body.iter().filter_map(|b| b.as_table()).collect();
    assert_eq!(tables.len(), 2);
    assert!(tables[0].props.bidi_visual, "w:bidiVisual reads as a right-to-left table");
    assert_eq!(tables[0].props.indent, Some(18.0), "the indent is kept (measured from the right)");
    assert!(!tables[1].props.bidi_visual, "w:val=0 turns it off");
    assert!(d.last_section.rtl, "w:bidi in sectPr is a right-to-left section");
    let bytes = craft_docx::write(&d).unwrap();
    let xml = document_xml(&bytes);
    assert_eq!(xml.matches("<w:bidiVisual/>").count(), 1, "{xml}");
    // CT_TblPr is a sequence: tblStyle, tblpPr, tblOverlap, bidiVisual, … tblW, jc, … tblInd.
    let pos = |t: &str| xml.find(t).unwrap_or_else(|| panic!("{t} missing: {xml}"));
    assert!(pos("<w:bidiVisual/>") < pos("<w:tblW"));
    let r = craft_docx::read(&bytes).unwrap();
    let again: Vec<bool> = r.body.iter().filter_map(|b| b.as_table()).map(|t| t.props.bidi_visual).collect();
    assert_eq!(again, vec![true, false]);
    assert!(r.last_section.rtl && r.last_section.columns.count == 2);
}

/// A package whose body is `body` and whose styles part holds `styles`.
fn docx_with_styles(body: &str, styles: &str) -> Vec<u8> {
    let ns = r#"xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main""#;
    let root = r#"<?xml version="1.0" encoding="UTF-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/></Relationships>"#;
    let rels = r#"<?xml version="1.0" encoding="UTF-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rIdS" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles" Target="styles.xml"/></Relationships>"#;
    let doc = format!(r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><w:document {ns}><w:body>{body}</w:body></w:document>"#);
    let st = format!(r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><w:styles {ns}>{styles}</w:styles>"#);
    zip(&[
        ("_rels/.rels", root.as_bytes()),
        ("word/_rels/document.xml.rels", rels.as_bytes()),
        ("word/document.xml", doc.as_bytes()),
        ("word/styles.xml", st.as_bytes()),
    ])
}

/// Thai text draws in the complex-script formatting only where Word draws it so (measured in Word
/// for Windows; run defaults Angsana New 22 pt, complex script Tahoma 11 pt bold). Without
/// `w:cs` or `w:rtl` on the run, its paragraph style or the run defaults, Thai text measures as
/// Angsana New 22 pt, whatever its language, `w:hint` or character style.
#[test]
fn thai_text_takes_the_complex_script_formatting_only_in_a_complex_script_run() {
    let thai = "ทดสอบ ภาษาไทย";
    let defaults = |extra: &str| {
        format!(
            r#"<w:docDefaults><w:rPrDefault><w:rPr><w:rFonts w:ascii="Angsana New" w:hAnsi="Angsana New" w:cs="Tahoma"/><w:bCs/><w:sz w:val="44"/><w:szCs w:val="22"/>{extra}</w:rPr></w:rPrDefault></w:docDefaults>
<w:style w:type="paragraph" w:default="1" w:styleId="Normal"><w:name w:val="Normal"/></w:style>
<w:style w:type="paragraph" w:styleId="CsPara"><w:name w:val="CsPara"/><w:basedOn w:val="Normal"/><w:rPr><w:cs/></w:rPr></w:style>
<w:style w:type="character" w:styleId="CsChar"><w:name w:val="CsChar"/><w:rPr><w:cs/></w:rPr></w:style>
<w:style w:type="character" w:styleId="CsOff"><w:name w:val="CsOff"/><w:rPr><w:cs w:val="0"/></w:rPr></w:style>
<w:style w:type="character" w:styleId="RtlChar"><w:name w:val="RtlChar"/><w:rPr><w:rtl/></w:rPr></w:style>
<w:style w:type="table" w:styleId="CsTable"><w:name w:val="CsTable"/><w:rPr><w:cs/></w:rPr></w:style>
<w:style w:type="table" w:styleId="SizeTable"><w:name w:val="SizeTable"/><w:rPr><w:sz w:val="30"/><w:szCs w:val="16"/></w:rPr></w:style>"#
        )
    };
    let latin = ("Angsana New", 22.0, false);
    let complex = ("Tahoma", 11.0, true);
    let run = |rpr: &str| format!(r#"<w:p><w:r><w:rPr>{rpr}</w:rPr><w:t xml:space="preserve">{thai}</w:t></w:r></w:p>"#);
    let styled = |p: &str, rpr: &str| {
        format!(r#"<w:p><w:pPr><w:pStyle w:val="{p}"/></w:pPr><w:r><w:rPr>{rpr}</w:rPr><w:t xml:space="preserve">{thai}</w:t></w:r></w:p>"#)
    };
    let in_table = |style: &str| {
        format!(
            r#"<w:tbl><w:tblPr><w:tblStyle w:val="{style}"/></w:tblPr><w:tblGrid><w:gridCol w:w="6000"/></w:tblGrid><w:tr><w:tc>{}</w:tc></w:tr></w:tbl>"#,
            run("")
        )
    };
    let cs_off = r#"<w:rStyle w:val="CsOff"/>"#;
    let cases: Vec<(&str, String, String, (&str, f32, bool))> = vec![
        ("plain", defaults(""), run(""), latin),
        ("bidi language", defaults(""), run(r#"<w:lang w:val="th-TH" w:bidi="th-TH"/>"#), latin),
        ("hint", defaults(""), run(r#"<w:rFonts w:hint="cs"/>"#), latin),
        ("character style", defaults(""), run(r#"<w:rStyle w:val="CsChar"/>"#), latin),
        ("character style rtl", defaults(""), run(r#"<w:rStyle w:val="RtlChar"/>"#), latin),
        ("run cs", defaults(""), run("<w:cs/>"), complex),
        ("run rtl", defaults(""), run("<w:rtl/>"), complex),
        ("paragraph style", defaults(""), styled("CsPara", ""), complex),
        ("paragraph style, run cs off", defaults(""), styled("CsPara", r#"<w:cs w:val="0"/>"#), latin),
        ("run defaults", defaults("<w:cs/>"), run(""), complex),
        // A character style's `w:cs w:val="0"` doesn't turn the paragraph style's or the run
        // defaults' off either.
        ("paragraph style, character style cs off", defaults(""), styled("CsPara", cs_off), complex),
        ("run defaults, character style cs off", defaults("<w:cs/>"), run(cs_off), complex),
        // A table style's `w:cs` counts, and its sizes are the run's.
        ("table style", defaults(""), in_table("CsTable"), complex),
        ("table style sizes", defaults(""), in_table("SizeTable"), ("Angsana New", 15.0, false)),
    ];
    let check = |d: &Document, name: &str, want: (&str, f32, bool), when: &str| {
        let (p, table) = match &*d.body[0] {
            craft_wordmodel::Block::Table(t) => {
                (t.rows[0].cells[0].blocks[0].as_para().unwrap(), d.styles.table_cells_chr(t).map(|c| c[0][0].clone()))
            }
            b => (b.as_para().unwrap(), None),
        };
        let rc = d.styles.resolve_char_in(p.props.style.as_deref(), table.as_ref(), &p.runs[0].props);
        for ch in p.text.chars() {
            let drawn = if rc.uses_complex(ch) { rc.complex() } else { rc.clone() };
            assert_eq!((drawn.font.as_str(), drawn.size, drawn.bold), want, "{name} {when}: {ch:?}");
        }
        let c = &p.runs[0].props;
        assert_eq!((c.font_cs.as_deref(), c.size_cs, c.bold_cs), (None, None, None), "{name} {when}: nothing is pinned");
    };
    for (name, styles, body, want) in &cases {
        let d = craft_docx::read(&docx_with_styles(body, styles)).unwrap();
        check(&d, name, *want, "read");
        let again = craft_docx::read(&craft_docx::write(&d).unwrap()).unwrap();
        check(&again, name, *want, "after a save");
    }
    // Latin text is left as it was; Arabic text in a run that says neither `w:rtl` nor `w:cs`
    // follows the Thai rule (see `hebrew_and_arabic_text_outside_a_complex_script_run_takes_its_own_formatting`).
    let body = r#"<w:p><w:r><w:t>Latin only</w:t></w:r></w:p><w:p><w:r><w:t>سلام</w:t></w:r></w:p>"#;
    let d = craft_docx::read(&docx_with_styles(body, &defaults(""))).unwrap();
    let marks: Vec<_> = paras(&d).iter().map(|p| p.runs[0].props.cs).collect();
    assert_eq!(marks, [None, Some(false)]);
    // Latin text follows the same rule (measured): a character style's `w:cs` or `w:rtl` leaves it in the
    // run's own formatting, a character style's `w:cs w:val="0"` under a paragraph style's
    // `w:cs` in the complex-script formatting.
    let latin_in =
        |p: &str, rpr: &str| format!(r#"<w:p><w:pPr><w:pStyle w:val="{p}"/></w:pPr><w:r><w:rPr>{rpr}</w:rPr><w:t>Latin</w:t></w:r></w:p>"#);
    let body =
        latin_in("Normal", r#"<w:rStyle w:val="CsChar"/>"#) + &latin_in("CsPara", cs_off) + &latin_in("Normal", r#"<w:rStyle w:val="RtlChar"/>"#);
    let d = craft_docx::read(&docx_with_styles(&body, &defaults(""))).unwrap();
    let again = craft_docx::read(&craft_docx::write(&d).unwrap()).unwrap();
    for (d, when) in [(&d, "read"), (&again, "after a save")] {
        let drawn: Vec<_> = paras(d)
            .iter()
            .map(|p| {
                let rc = d.styles.resolve_char(p.props.style.as_deref(), &p.runs[0].props);
                let c = if rc.uses_complex('L') { rc.complex() } else { rc };
                (c.font, c.size)
            })
            .collect();
        assert_eq!(drawn, [("Angsana New".to_string(), 22.0), ("Tahoma".to_string(), 11.0), ("Angsana New".to_string(), 22.0)], "{when}");
    }
}

/// Measured in Word for Windows: Hebrew and Arabic text in a run that says neither `w:rtl` nor
/// `w:cs` is drawn in the run's other font, size and bold, in a paragraph of either direction, as
/// Thai is; `w:rtl` or `w:cs` on the run draws it in the complex-script ones. It reads that way, and
/// after a save (where its pieces are written `w:rtl`) it still draws the same.
#[test]
fn hebrew_and_arabic_text_outside_a_complex_script_run_takes_its_own_formatting() {
    let styles = r#"<w:docDefaults><w:rPrDefault><w:rPr><w:rFonts w:ascii="Courier New" w:hAnsi="Courier New" w:cs="Tahoma"/><w:sz w:val="20"/><w:szCs w:val="40"/></w:rPr></w:rPrDefault></w:docDefaults>
<w:style w:type="paragraph" w:default="1" w:styleId="Normal"><w:name w:val="Normal"/></w:style>"#;
    let drawn = |d: &Document| {
        let p = paras(d)[0];
        let ch = p.text.chars().next().unwrap();
        let rc = d.styles.resolve_char(p.props.style.as_deref(), &p.runs[0].props);
        if rc.uses_complex(ch) { (rc.font_cs.clone(), rc.size_cs, rc.bold_cs) } else { (rc.font.clone(), rc.size, rc.bold) }
    };
    let ordinary = |bold| (String::from("Courier New"), 10.0, bold);
    let complex = (String::from("Tahoma"), 20.0, false);
    for (script, text) in [("Hebrew", "שלום עולם"), ("Arabic", "مرحبا بالعالم")] {
        for (dir, ppr) in [("left to right", ""), ("right to left", "<w:pPr><w:bidi/></w:pPr>")] {
            for (what, rpr, want) in [
                ("nothing", "", ordinary(false)),
                ("bold", "<w:b/>", ordinary(true)),
                ("w:rtl", "<w:rtl/>", complex.clone()),
                ("w:cs", "<w:cs/>", complex.clone()),
            ] {
                let case = format!("{script}, {dir} paragraph, a run with {what}");
                let body = format!(r#"<w:p>{ppr}<w:r><w:rPr>{rpr}</w:rPr><w:t xml:space="preserve">{text}</w:t></w:r></w:p>"#);
                let d = craft_docx::read(&docx_with_styles(&body, styles)).unwrap();
                assert_eq!(drawn(&d), want, "{case}: read");
                let saved = craft_docx::write(&d).unwrap();
                assert_eq!(drawn(&craft_docx::read(&saved).unwrap()), want, "{case}: saved and read back");
                if what == "nothing" {
                    let xml = document_xml(&saved);
                    assert!(
                        xml.contains("<w:rtl/>") && xml.contains(r#"w:cs="Courier New""#) && xml.contains(r#"<w:szCs w:val="20"/>"#),
                        "{case}: {xml}"
                    );
                }
            }
        }
    }
}

/// Measured in Word for Windows: Thai text as a field's result follows the same rule as ordinary
/// text, also when the reader keeps the field as one object with its result.
#[test]
fn a_fields_thai_result_takes_the_complex_script_formatting_only_in_a_complex_script_run() {
    let styles = r#"<w:docDefaults><w:rPrDefault><w:rPr><w:rFonts w:ascii="Angsana New" w:hAnsi="Angsana New" w:cs="Tahoma"/><w:sz w:val="20"/><w:szCs w:val="40"/></w:rPr></w:rPrDefault></w:docDefaults>
<w:style w:type="paragraph" w:default="1" w:styleId="Normal"><w:name w:val="Normal"/></w:style>"#;
    let field = |rpr: &str| {
        let r = |inner: &str| format!("<w:r><w:rPr>{rpr}</w:rPr>{inner}</w:r>");
        format!(
            "<w:p>{}{}{}{}{}</w:p>",
            r(r#"<w:fldChar w:fldCharType="begin"/>"#),
            r(r#"<w:instrText xml:space="preserve"> QUOTE "x" </w:instrText>"#),
            r(r#"<w:fldChar w:fldCharType="separate"/>"#),
            r("<w:t>ทดสอบ</w:t>"),
            r(r#"<w:fldChar w:fldCharType="end"/>"#)
        )
    };
    let drawn = |d: &Document| {
        let p = paras(d)[0];
        let at = p.text.find(craft_wordmodel::para::OBJ).expect("the field is one object");
        let run = p.runs.iter().scan(0, |end, r| {
            let start = *end;
            *end += r.len;
            Some((start, r))
        });
        let (_, run) = run.into_iter().find(|(start, r)| *start <= at && at < start + r.len).unwrap();
        let rc = d.styles.resolve_char(p.props.style.as_deref(), &run.props);
        if rc.uses_complex('ท') { (rc.font_cs.clone(), rc.size_cs) } else { (rc.font.clone(), rc.size) }
    };
    for (what, rpr, want) in [("nothing", "", ("Angsana New", 10.0)), ("w:cs", "<w:cs/>", ("Tahoma", 20.0))] {
        let d = craft_docx::read(&docx_with_styles(&field(rpr), styles)).unwrap();
        assert_eq!(drawn(&d), (want.0.to_string(), want.1), "a run with {what}: read");
        let again = craft_docx::read(&craft_docx::write(&d).unwrap()).unwrap();
        assert_eq!(drawn(&again), (want.0.to_string(), want.1), "a run with {what}: after a save");
    }
}

/// Hebrew in a run that says neither `w:rtl` nor `w:cs`, where nothing gives an ordinary font but
/// the run defaults give a complex-script one: WordCraft draws it in its body font, and saving
/// (which writes the Hebrew `w:rtl`) must name that font as the complex-script one, or the saved
/// file draws the inherited Tahoma.
#[test]
fn hebrew_outside_a_complex_script_run_keeps_its_body_font_after_a_save() {
    let styles = r#"<w:docDefaults><w:rPrDefault><w:rPr><w:rFonts w:cs="Tahoma"/><w:sz w:val="20"/><w:szCs w:val="40"/></w:rPr></w:rPrDefault></w:docDefaults>
<w:style w:type="paragraph" w:default="1" w:styleId="Normal"><w:name w:val="Normal"/></w:style>"#;
    let drawn = |d: &Document| {
        let p = paras(d)[0];
        let ch = p.text.chars().next().unwrap();
        let rc = d.styles.resolve_char(p.props.style.as_deref(), &p.runs[0].props);
        if rc.uses_complex(ch) { (rc.font_cs.clone(), rc.size_cs) } else { (rc.font.clone(), rc.size) }
    };
    let body = r#"<w:p><w:r><w:t xml:space="preserve">שלום עולם</w:t></w:r></w:p>"#;
    let d = craft_docx::read(&docx_with_styles(body, styles)).unwrap();
    let want = (craft_wordmodel::styles::BODY_FONT.to_string(), 10.0);
    assert_eq!(drawn(&d), want, "read");
    let again = craft_docx::read(&craft_docx::write(&d).unwrap()).unwrap();
    assert_eq!(drawn(&again), want, "saved and read back");
}

/// Hebrew in a run that says neither `w:rtl` nor `w:cs`, where nothing names a font at all,
/// ordinary or complex script: WordCraft draws it in its body font, and saving names that font as
/// the complex-script one of the `w:rtl` piece, or the saved file draws whatever the run defaults
/// give a right-to-left run instead (Times New Roman, read back).
#[test]
fn hebrew_with_no_font_named_anywhere_keeps_its_body_font_after_a_save() {
    let mut d = Document::new();
    let sheet = std::sync::Arc::make_mut(&mut d.styles);
    sheet.default_chr = CharProps { size: Some(12.0), ..Default::default() };
    d.body = vec![para_block(Paragraph::with_text("שלום עולם", CharProps::default()))];
    let drawn = |d: &Document| {
        let p = paras(d)[0];
        let rc = d.styles.resolve_char(p.props.style.as_deref(), &p.runs[0].props);
        assert!(rc.uses_complex('ש'));
        (rc.font_cs.clone(), rc.size_cs)
    };
    let want = (craft_wordmodel::styles::BODY_FONT.to_string(), 12.0);
    assert_eq!(drawn(&d), want, "in WordCraft");
    let bytes = craft_docx::write(&d).unwrap();
    let xml = document_xml(&bytes);
    assert!(xml.contains(&format!(r#"w:cs="{}""#, craft_wordmodel::styles::BODY_FONT)), "the right-to-left piece names the body font: {xml}");
    assert_eq!(drawn(&craft_docx::read(&bytes).unwrap()), want, "saved and read back");
}

/// A complex-script theme slot (`w:cstheme`) on the run or inherited, with no complex-script font
/// named: WordCraft draws Hebrew outside a `w:cs` run in the run's ordinary font, or its body font
/// where nothing names one, never in the slot's. The right-to-left piece a save writes names that
/// font and no slot of its own, which Word would read over it (measured in Word for Windows: a
/// run's `w:cs` wins over an inherited `w:cstheme`, not over its own).
#[test]
fn hebrew_beside_a_complex_script_theme_slot_keeps_its_font_after_a_save() {
    use craft_wordmodel::props::ThemeFont;
    let body_font = craft_wordmodel::styles::BODY_FONT;
    for cs in [None, Some(false)] {
        for (font, want) in [(Some("Georgia"), "Georgia"), (None, body_font)] {
            for own in [false, true] {
                let case = format!("w:cs {cs:?}, ordinary font {font:?}, the slot {}", if own { "on the run" } else { "inherited" });
                let slot = Some(ThemeFont::MinorBidi);
                let mut d = Document::new();
                std::sync::Arc::make_mut(&mut d.styles).default_chr =
                    CharProps { font: font.map(str::to_string), size: Some(12.0), font_cs_theme: slot.filter(|_| !own), ..Default::default() };
                let props = CharProps { cs, font_cs_theme: slot.filter(|_| own), ..Default::default() };
                d.body = vec![para_block(Paragraph::with_text("שלום עולם", props))];
                let drawn = |d: &Document| {
                    let p = paras(d)[0];
                    let rc = d.styles.resolve_char(p.props.style.as_deref(), &p.runs[0].props);
                    if rc.uses_complex('ש') { rc.font_cs } else { rc.font }
                };
                assert_eq!(drawn(&d), want, "{case}: in WordCraft");
                let bytes = craft_docx::write(&d).unwrap();
                let xml = document_xml(&bytes);
                assert!(xml.contains("<w:rtl/>") && xml.contains(&format!(r#"w:cs="{want}""#)), "{case}: {xml}");
                let run = xml.split("<w:r>").nth(1).and_then(|r| r.split("</w:r>").next()).unwrap();
                assert!(!run.contains("w:cstheme"), "{case}: the slot would win in Word: {run}");
                assert_eq!(drawn(&craft_docx::read(&bytes).unwrap()), want, "{case}: saved and read back");
            }
        }
    }
}

/// A table whose grid holds more columns than a file can (63): the file gets the first 63, and a
/// cell's table style parts are those of the written grid, so Hebrew in its last column keeps the
/// Last Column part's size (30 pt over the whole table's 10 pt) after a save.
#[test]
fn hebrew_in_a_too_wide_tables_last_column_keeps_its_size_after_a_save() {
    let styles = r#"<w:style w:type="paragraph" w:default="1" w:styleId="Normal"><w:name w:val="Normal"/></w:style>
<w:style w:type="table" w:styleId="T"><w:name w:val="T"/><w:rPr><w:sz w:val="20"/><w:szCs w:val="20"/></w:rPr>
<w:tblStylePr w:type="lastCol"><w:rPr><w:sz w:val="60"/><w:szCs w:val="60"/></w:rPr></w:tblStylePr></w:style>"#;
    let grid: String = (0..63).map(|_| r#"<w:gridCol w:w="100"/>"#).collect();
    let body = format!(
        r#"<w:tbl><w:tblPr><w:tblStyle w:val="T"/><w:tblLook w:val="0080" w:lastColumn="1"/></w:tblPr><w:tblGrid>{grid}</w:tblGrid><w:tr><w:tc><w:tcPr><w:gridSpan w:val="63"/></w:tcPr><w:p><w:r><w:t>שלום</w:t></w:r></w:p></w:tc></w:tr></w:tbl><w:p/>"#
    );
    let drawn = |d: &Document| {
        let t = d.body.iter().find_map(|b| b.as_table()).unwrap();
        let chr = d.styles.table_cells_chr(t).unwrap();
        let p = t.rows[0].cells[0].blocks[0].as_para().unwrap();
        let rc = d.styles.resolve_char_in(p.props.style.as_deref(), Some(&chr[0][0]), &p.runs[0].props);
        if rc.uses_complex('ש') { rc.size_cs } else { rc.size }
    };
    let mut d = craft_docx::read(&docx_with_styles(&body, styles)).unwrap();
    assert_eq!(drawn(&d), 30.0, "read");
    // The grid grows a 64th column (as editing can), past what a file holds.
    for b in d.body.iter_mut() {
        if let craft_wordmodel::Block::Table(t) = std::sync::Arc::make_mut(b) {
            t.grid.push(5.0);
        }
    }
    assert_eq!(drawn(&d), 30.0, "64 columns in the model, 63 counted");
    let again = craft_docx::read(&craft_docx::write(&d).unwrap()).unwrap();
    assert_eq!(drawn(&again), 30.0, "saved and read back");
}

/// Measured in Word for Windows: Hebrew in a run whose character style says `w:rtl` (or `w:cs`),
/// the run itself saying neither, is drawn and ordered exactly as in a run that says nothing (the
/// run defaults' Courier New 10 pt, not their complex-script Tahoma 20 pt). It reads that way and
/// draws the same after a save.
#[test]
fn hebrew_in_a_right_to_left_character_style_is_drawn_as_word_draws_it() {
    let styles = r#"<w:docDefaults><w:rPrDefault><w:rPr><w:rFonts w:ascii="Courier New" w:hAnsi="Courier New" w:cs="Tahoma"/><w:sz w:val="20"/><w:szCs w:val="40"/></w:rPr></w:rPrDefault></w:docDefaults>
<w:style w:type="paragraph" w:default="1" w:styleId="Normal"><w:name w:val="Normal"/></w:style>
<w:style w:type="character" w:styleId="RtlChar"><w:name w:val="Rtl Char"/><w:rPr><w:rtl/></w:rPr></w:style>"#;
    let body = r#"<w:p><w:r><w:rPr><w:rStyle w:val="RtlChar"/></w:rPr><w:t xml:space="preserve">שלום עולם abc</w:t></w:r></w:p>"#;
    let drawn = |d: &Document| {
        let p = paras(d)[0];
        let rc = d.styles.resolve_char(p.props.style.as_deref(), &p.runs[0].props);
        let ch = p.text.chars().next().unwrap();
        if rc.uses_complex(ch) { (rc.font_cs.clone(), rc.size_cs) } else { (rc.font.clone(), rc.size) }
    };
    let want = (String::from("Courier New"), 10.0);
    let d = craft_docx::read(&docx_with_styles(body, styles)).unwrap();
    assert_eq!(drawn(&d), want, "read");
    let again = craft_docx::read(&craft_docx::write(&d).unwrap()).unwrap();
    assert_eq!(paras(&again)[0].text, "שלום עולם abc", "saved and read back: the text in its order");
    assert_eq!(drawn(&again), want, "saved and read back");
}
