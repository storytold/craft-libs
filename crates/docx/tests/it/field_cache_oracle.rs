//! Original synthetic cases for a cached field result that mixes a symbol (ECMA-376 Part 1
//! §17.3.3.30 `w:sym`) with ordinary text (§17.16.18 `w:fldChar`). The fonts are named after the
//! repository's own test faces; no font file, display or external document is used, and every run
//! fixes its size. Each case compares the characters of a cached result with the same runs as
//! ordinary text: both must end in the same font runs, which is what a shaper measures.
use craft_wordmodel::para::OBJ;
use craft_wordmodel::{Document, InlineObject, Paragraph, Path, StoryRef};

/// The text's font.
const TEXT: &str = "Noto Sans";
/// The symbol's own font.
const SYMBOLS: &str = "Noto Sans Symbols 2";
/// A script set in a font of its own.
const CJK: &str = "Noto Sans CJK SC";
/// U+F061 in the symbol font.
const SYMBOL: char = '\u{F061}';
const NBSP: char = '\u{A0}';
const SHY: char = '\u{AD}';

fn run(font: &str, body: &str) -> String {
    format!(r#"<w:r><w:rPr><w:rFonts w:ascii="{font}" w:hAnsi="{font}"/><w:sz w:val="24"/><w:szCs w:val="24"/></w:rPr>{body}</w:r>"#)
}

fn text(t: &str) -> String {
    format!(r#"<w:t xml:space="preserve">{t}</w:t>"#)
}

fn sym(code: &str) -> String {
    format!(r#"<w:sym w:font="{SYMBOLS}" w:char="{code}"/>"#)
}

/// `runs` as a field's cached result: `w:fldSimple`, or the `w:fldChar` form.
fn cached(simple: bool, runs: &str) -> String {
    if simple {
        format!(r#"<w:fldSimple w:instr=" QUOTE x ">{runs}</w:fldSimple>"#)
    } else {
        format!(
            r#"<w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText xml:space="preserve"> QUOTE x </w:instrText></w:r><w:r><w:fldChar w:fldCharType="separate"/></w:r>{runs}<w:r><w:fldChar w:fldCharType="end"/></w:r>"#
        )
    }
}

/// Paragraph 0 holds `runs` as a cached field result, paragraph 1 the same runs as ordinary text.
fn document(simple: bool, runs: &str) -> Document {
    let body = format!(r#"<w:p>{}</w:p><w:p>{runs}</w:p><w:p><w:r><w:t>Outside.</w:t></w:r></w:p>"#, cached(simple, runs));
    let xml = format!(r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body>{body}</w:body></w:document>"#);
    craft_docx::read(&super::fixtures::zip(&[("word/document.xml", xml.as_bytes())])).unwrap()
}

/// An edit elsewhere in the document, saved and read back.
fn edited_save(doc: Document) -> Document {
    let mut doc = doc;
    doc.para_mut(StoryRef::Body, &Path::top(2)).unwrap().insert_text(0, "Edit. ", &Default::default()).unwrap();
    craft_docx::read(&craft_docx::write(&doc).unwrap()).unwrap()
}

/// Each character of `p` with the font it is shown in ([`craft_wordmodel::CharProps::shown_font`]),
/// as a shaper groups them into font runs before it measures them.
fn shown(p: &Paragraph) -> Vec<(char, String)> {
    let mut out = Vec::new();
    let (mut k, mut off) = (0, 0);
    for c in p.text.chars() {
        let font = p.props_of_char(off).shown_font().unwrap_or_default().to_string();
        if c == OBJ {
            if let Some(o) = p.objects.get(k) {
                out.extend(o.plain_text().chars().map(|c| (c, font.clone())));
            }
            k += 1;
        } else {
            out.push((c, font));
        }
        off += c.len_utf8();
    }
    out
}

fn runs_of(runs: &[(char, String)]) -> String {
    runs.iter().map(|(c, f)| format!("U+{:04X} in {f:?}", u32::from(*c))).collect::<Vec<_>>().join(", ")
}

fn still_a_field(p: &Paragraph) -> bool {
    p.objects.iter().any(|o| matches!(o, InlineObject::Field { .. } | InlineObject::FieldStart { .. }))
}

/// Paragraph 0 (the cached result: whether it is still a field, its text and its font runs) and
/// the font runs of paragraph 1 (the same runs as ordinary text) after `saves` edited saves.
fn after_saves(simple: bool, runs: &str, saves: usize) -> (bool, String, Vec<(char, String)>, Vec<(char, String)>) {
    let mut doc = document(simple, runs);
    for _ in 0..saves {
        doc = edited_save(doc);
    }
    let (cached, plain) = (doc.body[0].as_para().unwrap(), doc.body[1].as_para().unwrap());
    (still_a_field(cached), cached.plain_text(), shown(cached), shown(plain))
}

fn assert_text_font(save: usize, runs: &[(char, String)], range: std::ops::Range<usize>) {
    for (c, font) in &runs[range] {
        assert_eq!(font, TEXT, "save {save}: U+{:04X} is shown in {font:?}, not the text font {TEXT:?}", u32::from(*c));
    }
}

/// A symbol, then ordinary text in the same cached result: the text is not the symbol's, so it is
/// laid out in the text's font after a save, as the same runs are outside a field.
#[test]
fn text_after_a_symbol_in_a_cached_result_keeps_the_text_font() {
    let runs = format!("{}{}", run(TEXT, &sym("F061")), run(TEXT, &text("co operate")));
    for simple in [true, false] {
        for save in 1..=2 {
            let (field, text, cached, plain) = after_saves(simple, &runs, save);
            assert!(field, "the result is no longer a field: {}", runs_of(&cached));
            assert_eq!(text, format!("{SYMBOL}co operate"));
            assert_eq!(cached[1..], plain[1..], "save {save}: the cached result and the same runs as ordinary text differ");
            assert_text_font(save, &cached, 1..cached.len());
        }
    }
}

/// The no-break space (U+00A0) and the soft hyphen (U+00AD) right after a symbol: both stay those
/// characters and stay in the text's font.
#[test]
fn no_break_space_and_soft_hyphen_after_a_symbol_keep_the_text_font() {
    let runs = format!("{}{}", run(TEXT, &sym("F061")), run(TEXT, &text(&format!("{NBSP}co{SHY}operate"))));
    for simple in [true, false] {
        for save in 1..=2 {
            let (field, text, cached, plain) = after_saves(simple, &runs, save);
            assert!(field, "the result is no longer a field: {}", runs_of(&cached));
            assert_eq!(text, format!("{SYMBOL}{NBSP}co{SHY}operate"));
            assert_eq!((cached[1].0, cached[4].0), (NBSP, SHY));
            assert_eq!(cached[1..], plain[1..], "save {save}: the cached result and the same runs as ordinary text differ");
            assert_text_font(save, &cached, 1..cached.len());
        }
    }
}

/// A script set in a font of its own, after a symbol: it is not saved in the symbol's font either,
/// and the text around it keeps the text's font.
#[test]
fn other_script_after_a_symbol_is_not_saved_in_the_symbol_font() {
    let runs = format!("{}{}{}", run(TEXT, &sym("F061")), run(CJK, &text("日本語")), run(TEXT, &text(" water")));
    for simple in [true, false] {
        for save in 1..=2 {
            let (field, text, cached, _) = after_saves(simple, &runs, save);
            assert!(field, "the result is no longer a field: {}", runs_of(&cached));
            assert_eq!(text, format!("{SYMBOL}日本語 water"));
            for (c, font) in &cached[1..4] {
                assert_ne!(font, SYMBOLS, "save {save}: U+{:04X} is shown in the symbol's font {SYMBOLS:?}", u32::from(*c));
            }
            assert_text_font(save, &cached, 4..cached.len());
        }
    }
}

/// Control: with the symbol not first, the result has no symbol font of its own, and the text
/// before and after the symbol keeps its font through saves.
#[test]
fn text_before_a_symbol_in_a_cached_result_keeps_its_font() {
    let runs = format!("{}{}{}", run(TEXT, &text("co")), run(TEXT, &sym("F061")), run(TEXT, &text(&format!("{NBSP}op{SHY}erate"))));
    for simple in [true, false] {
        for save in 1..=2 {
            let (field, text, cached, _) = after_saves(simple, &runs, save);
            assert!(field, "the result is no longer a field: {}", runs_of(&cached));
            assert_eq!(text, format!("co{SYMBOL}{NBSP}op{SHY}erate"));
            assert_text_font(save, &cached, 0..2);
            assert_text_font(save, &cached, 3..cached.len());
        }
    }
}
