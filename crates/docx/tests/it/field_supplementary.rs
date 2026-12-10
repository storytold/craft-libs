//! Synthetic cached-field boundaries (ECMA-376 Part 1 §§17.3.3.30 and 17.16.18).
//! Font names are invented; no font files, private documents or display are used.
use std::io::Read;

use craft_wordmodel::para::OBJ;
use craft_wordmodel::{Document, InlineObject, Paragraph, Path, StoryRef};

const BODY: &str = "Synthetic Body";
const SYMBOLS: &str = "Synthetic Symbols";
const SYMBOL: char = '\u{F041}';

type Glyph = (char, String, Option<String>);

fn run(body: &str) -> String {
    format!(r#"<w:r><w:rPr><w:rFonts w:ascii="{BODY}" w:hAnsi="{BODY}" w:eastAsia="{BODY}"/></w:rPr>{body}</w:r>"#)
}

fn text(value: &str) -> String {
    run(&format!(r#"<w:t xml:space="preserve">{value}</w:t>"#))
}

fn symbol(font: &str, code: &str) -> String {
    run(&format!(r#"<w:sym w:font="{font}" w:char="{code}"/>"#))
}

fn pair(simple: bool, runs: &str) -> Document {
    let field = if simple {
        format!(r#"<w:fldSimple w:instr=" QUOTE x ">{runs}</w:fldSimple>"#)
    } else {
        format!(
            r#"<w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText xml:space="preserve"> QUOTE x </w:instrText></w:r><w:r><w:fldChar w:fldCharType="separate"/></w:r>{runs}<w:r><w:fldChar w:fldCharType="end"/></w:r>"#
        )
    };
    let xml = format!(
        r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body><w:p>{field}</w:p><w:p>{runs}</w:p><w:p><w:r><w:t>Outside.</w:t></w:r></w:p></w:body></w:document>"#
    );
    craft_docx::read(&super::fixtures::zip(&[("word/document.xml", xml.as_bytes())])).unwrap()
}

/// The font a renderer sees for each character, including a compact field's expanded result.
fn glyphs(p: &Paragraph) -> Vec<Glyph> {
    let mut glyphs = Vec::new();
    let mut object = 0;
    for (off, c) in p.text.char_indices() {
        let props = p.props_of_char(off);
        let font = props.shown_font().unwrap_or_default().to_string();
        let sym = props.sym_font.clone();
        if c == OBJ {
            let value = p.objects.get(object).expect("each object marker has its object");
            glyphs.extend(value.plain_text().chars().map(|c| (c, font.clone(), sym.clone())));
            object += 1;
        } else {
            glyphs.push((c, font, sym));
        }
    }
    glyphs
}

fn compact(p: &Paragraph) -> bool {
    matches!(p.objects.as_slice(), [InlineObject::Field { .. }])
}

fn still_field(p: &Paragraph) -> bool {
    p.objects.iter().any(|o| matches!(o, InlineObject::Field { .. } | InlineObject::FieldStart { .. }))
}

fn edited_save(mut doc: Document) -> (Document, String) {
    doc.para_mut(StoryRef::Body, &Path::top(2)).unwrap().insert_text(0, "Edit. ", &Default::default()).unwrap();
    let bytes = craft_docx::write(&doc).unwrap();
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(&bytes)).unwrap();
    let mut xml = String::new();
    zip.by_name("word/document.xml").unwrap().read_to_string(&mut xml).unwrap();
    (craft_docx::read(&bytes).unwrap(), xml)
}

/// Supplementary-plane text has its own font from the first read, not merely correct saved XML.
/// Both run orders and field encodings are checked. The same runs outside the field are the oracle.
/// Replacing the visibility test with a BMP-only bound breaks the symbol-first cases alone.
#[test]
fn supplementary_text_and_symbols_keep_their_fonts_from_first_read_through_saves() {
    let mut failed_cases = Vec::new();
    let mut cases = 0;
    for simple in [false, true] {
        for symbol_first in [false, true] {
            for (name, ordinary) in [("emoji", "\u{1F600}"), ("CJK Extension B", "\u{20000}")] {
                cases += 1;
                let case = format!("{name}, simple={simple}, symbol_first={symbol_first}");
                let sym = symbol(SYMBOLS, "F041");
                let txt = text(ordinary);
                let runs = if symbol_first { format!("{sym}{txt}") } else { format!("{txt}{sym}") };
                let expected = if symbol_first { format!("{SYMBOL}{ordinary}") } else { format!("{ordinary}{SYMBOL}") };
                let mut doc = pair(simple, &runs);
                let mut wrong_font = false;
                for stage in 0..=2 {
                    let (field, plain) = (doc.body[0].as_para().unwrap(), doc.body[1].as_para().unwrap());
                    assert_eq!(plain.plain_text(), expected, "{case}: non-empty fixture control");
                    assert_eq!(field.plain_text(), expected, "{case}: cached result text");
                    assert!(still_field(field), "{case}: the result must remain a field");
                    let (inside, outside) = (glyphs(field), glyphs(plain));
                    assert_eq!(outside.len(), 2, "{case}: both source runs must have been read");
                    for (c, font, sym_font) in &outside {
                        if *c == SYMBOL {
                            assert_eq!(font, SYMBOLS);
                            assert_eq!(sym_font.as_deref(), Some(SYMBOLS));
                        } else {
                            assert_eq!(font, BODY);
                            assert!(sym_font.is_none());
                        }
                    }
                    eprintln!("SUPPLEMENTARY {case} stage={stage} compact={} inside={inside:?} outside={outside:?}", compact(field));
                    wrong_font |= inside != outside;
                    if stage < 2 {
                        let (next, xml) = edited_save(doc);
                        // There are two copies of the input: one in the field and its ordinary-run oracle.
                        assert_eq!(xml.matches("w:char=\"F041\"").count(), 2, "{case}: preserve both symbol elements");
                        assert!(xml.contains(ordinary), "{case}: supplementary text is still written as text");
                        doc = next;
                    }
                }
                if wrong_font {
                    failed_cases.push(case);
                }
            }
        }
    }
    assert!(failed_cases.is_empty(), "{} of {cases} cases had incorrect in-memory fonts: {}", failed_cases.len(), failed_cases.join("; "));
}

/// Empty pieces, low controls and one symbol font retain the existing compact/range decisions.
/// In particular this is not a global conversion of every cached field to a range.
#[test]
fn empty_control_and_same_font_results_keep_their_existing_forms() {
    let sym = symbol(SYMBOLS, "F041");
    let tab = run("<w:tab/>");
    let cases = [
        ("empty result", String::new(), String::new(), true),
        ("empty text after symbol", format!("{sym}{}", text("")), SYMBOL.to_string(), true),
        ("empty text before symbol", format!("{}{sym}", text("")), SYMBOL.to_string(), true),
        ("tab after symbol", format!("{sym}{tab}"), format!("{SYMBOL}\t"), true),
        ("tab before symbol", format!("{tab}{sym}"), format!("\t{SYMBOL}"), false),
        ("low controls only", run("<w:tab/><w:br/>"), "\t\n".to_string(), true),
        ("one symbol font", format!("{sym}{}", symbol(SYMBOLS, "F042")), format!("{SYMBOL}\u{F042}"), true),
        ("two symbol fonts", format!("{sym}{}", symbol("Synthetic Other", "F042")), format!("{SYMBOL}\u{F042}"), false),
        ("ordinary supplementary text only", text("\u{1F600}\u{20000}"), "\u{1F600}\u{20000}".to_string(), true),
        ("empty symbol font", format!("{}{}", symbol("", "F041"), text("\u{1F600}")), format!("{SYMBOL}\u{1F600}"), true),
        // Preserve the prior lower-bound semantics too: DEL was counted as content, not a low control.
        ("DEL after symbol", format!("{sym}{}", text("\u{7F}")), format!("{SYMBOL}\u{7F}"), false),
    ];
    for simple in [false, true] {
        for (name, runs, expected, expected_compact) in &cases {
            let mut doc = pair(simple, runs);
            for stage in 0..=2 {
                let (field, plain) = (doc.body[0].as_para().unwrap(), doc.body[1].as_para().unwrap());
                assert_eq!(&plain.plain_text(), expected, "{name}: fixture content");
                assert_eq!(&field.plain_text(), expected, "{name}: field content");
                assert!(still_field(field), "{name}: field identity");
                assert_eq!(compact(field), *expected_compact, "{name}, simple={simple}, stage={stage}: compact/range changed");
                // Low control characters have no glyph font; their content and representation are checked above.
                let visible = |p: &Paragraph| glyphs(p).into_iter().filter(|(c, _, _)| *c >= ' ').collect::<Vec<_>>();
                assert_eq!(visible(field), visible(plain), "{name}, simple={simple}, stage={stage}: glyph fonts changed");
                eprintln!("CONTROL {name} simple={simple} stage={stage} compact={}", compact(field));
                if stage < 2 {
                    doc = edited_save(doc).0;
                }
            }
        }
    }
}
