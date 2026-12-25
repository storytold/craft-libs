//! A file in another language names its default paragraph style in that language (`Normale`), and
//! can also have a style with the id `Normal` from a template made in English, which Word shows as
//! "[Normal]". Word formats a paragraph that names no style, or a style the file lacks, with the
//! default, and one that names `Normal`, or a style based on it, with the other (measured in Word
//! for Windows, wordcraft#8064).

use craft_wordmodel::Document;
use craft_wordmodel::props::CharProps;
use std::io::Write;

const W: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";

fn docx(styles: &str) -> Vec<u8> {
    let root = r#"<?xml version="1.0" encoding="UTF-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/></Relationships>"#;
    let doc_rels = r#"<?xml version="1.0" encoding="UTF-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles" Target="styles.xml"/></Relationships>"#;
    let para = |style: &str, text: &str| {
        let ppr = if style.is_empty() { String::new() } else { format!(r#"<w:pPr><w:pStyle w:val="{style}"/></w:pPr>"#) };
        format!("<w:p>{ppr}<w:r><w:t>{text}</w:t></w:r></w:p>")
    };
    let body = [para("", "none"), para("Normal", "custom"), para("Child", "child"), para("Child2", "child2"), para("Missing", "missing")].concat();
    let doc = format!(r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><w:document xmlns:w="{W}"><w:body>{body}</w:body></w:document>"#);
    let styles = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><w:styles xmlns:w="{W}"><w:docDefaults><w:rPrDefault><w:rPr><w:rFonts w:ascii="Tahoma" w:hAnsi="Tahoma"/><w:sz w:val="24"/></w:rPr></w:rPrDefault></w:docDefaults>{styles}</w:styles>"#
    );
    let mut zw = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    for (name, xml) in [("_rels/.rels", root), ("word/document.xml", &doc), ("word/_rels/document.xml.rels", doc_rels), ("word/styles.xml", &styles)]
    {
        zw.start_file(name, zip::write::SimpleFileOptions::default()).unwrap();
        zw.write_all(xml.as_bytes()).unwrap();
    }
    zw.finish().unwrap().into_inner()
}

const NORMALE: &str = r#"<w:style w:type="paragraph" w:default="1" w:styleId="Normale"><w:name w:val="Normal"/><w:qFormat/><w:rPr><w:rFonts w:ascii="Courier New" w:hAnsi="Courier New"/><w:sz w:val="28"/></w:rPr></w:style>"#;
const CUSTOM: &str = r#"<w:style w:type="paragraph" w:customStyle="1" w:styleId="Normal"><w:name w:val="[Normal]"/><w:rPr><w:rFonts w:ascii="Arial" w:hAnsi="Arial"/><w:sz w:val="20"/></w:rPr></w:style>"#;
const CHILDREN: &str = r#"<w:style w:type="paragraph" w:styleId="Child"><w:name w:val="Child"/><w:basedOn w:val="Normal"/><w:rPr><w:i/></w:rPr></w:style><w:style w:type="paragraph" w:styleId="Child2"><w:name w:val="Child2"/><w:basedOn w:val="Normale"/><w:rPr><w:i/></w:rPr></w:style>"#;

/// Each paragraph's style, font and size, as the model formats it.
fn formatted(d: &Document) -> Vec<(Option<String>, String, f32)> {
    d.body
        .iter()
        .filter_map(|b| b.as_para())
        .map(|p| {
            let style = p.props.style.clone();
            let c = d.styles.resolve_char(Some(style.as_deref().unwrap_or("Normal")), &CharProps::default());
            (style, c.font, c.size)
        })
        .collect()
}

fn as_word_formats_it(d: &Document, custom: &str) {
    as_word_formats_it_named(d, custom, ("Normal", "[Normal]"));
}

fn as_word_formats_it_named(d: &Document, custom: &str, (default_name, custom_name): (&str, &str)) {
    let got = formatted(d);
    let fonts: Vec<(&str, f32)> = got.iter().map(|(_, f, s)| (f.as_str(), *s)).collect();
    assert_eq!(fonts, [("Courier New", 14.0), ("Arial", 10.0), ("Arial", 10.0), ("Courier New", 14.0), ("Courier New", 14.0)], "{got:?}");
    assert_eq!(got[1].0.as_deref(), Some(custom));
    assert_eq!(d.styles.get("Normal").unwrap().name, default_name);
    assert_eq!(d.styles.get(custom).unwrap().name, custom_name);
    assert_eq!(d.styles.get("Child").unwrap().based_on.as_deref(), Some(custom));
    assert_eq!(d.styles.get("Child2").unwrap().based_on.as_deref(), Some("Normal"));
}

#[test]
fn a_style_with_the_id_normal_beside_a_localized_default_keeps_its_own_formatting() {
    for styles in [format!("{NORMALE}{CUSTOM}{CHILDREN}"), format!("{CUSTOM}{NORMALE}{CHILDREN}")] {
        let d = craft_docx::read(&docx(&styles)).unwrap();
        as_word_formats_it(&d, "Normal0");
        // A save writes the default as `Normal` and the other under its new id, which read again
        // format the same.
        let again = craft_docx::read(&craft_docx::write(&d).unwrap()).unwrap();
        as_word_formats_it(&again, "Normal0");
    }
}

/// The same with a default of another name and a style named Normal, flagged `on`.
#[test]
fn a_default_of_another_name_beside_a_style_named_normal_formats_unstyled_paragraphs() {
    let body = r#"<w:style w:type="paragraph" w:default="on" w:styleId="Body"><w:name w:val="Body"/><w:rPr><w:rFonts w:ascii="Courier New" w:hAnsi="Courier New"/><w:sz w:val="28"/></w:rPr></w:style>"#;
    let normal = CUSTOM.replace(r#" w:customStyle="1""#, "").replace("[Normal]", "Normal");
    let children = CHILDREN.replace("Normale", "Body");
    for styles in [format!("{normal}{body}{children}"), format!("{body}{normal}{children}")] {
        let d = craft_docx::read(&docx(&styles)).unwrap();
        as_word_formats_it_named(&d, "Normal0", ("Body", "Normal"));
    }
}

#[test]
fn the_other_style_takes_an_id_the_file_doesnt_use() {
    let taken = r#"<w:style w:type="paragraph" w:styleId="Normal0"><w:name w:val="Taken"/></w:style>"#;
    let d = craft_docx::read(&docx(&format!("{NORMALE}{taken}{CUSTOM}{CHILDREN}"))).unwrap();
    as_word_formats_it(&d, "Normal1");
    assert_eq!(d.styles.get("Normal0").unwrap().name, "Taken");
}

#[test]
fn a_style_with_the_id_normal_flagged_the_default_stays_normal() {
    let flagged = CUSTOM.replace(r#"w:customStyle="1""#, r#"w:default="1""#);
    let d = craft_docx::read(&docx(&format!("{NORMALE}{flagged}{CHILDREN}"))).unwrap();
    assert_eq!(d.styles.get("Normal").unwrap().name, "[Normal]");
    assert!(d.styles.get("Normale").is_some());
    assert!(d.styles.get("Normal0").is_none());
}

/// A character style with the id `Normal`, flagged the default character style, is no paragraph
/// default: the paragraph default still becomes `Normal`, and the character style takes a free id.
#[test]
fn a_character_style_with_the_id_normal_flagged_the_default_is_moved_aside() {
    let character = r#"<w:style w:type="character" w:default="1" w:styleId="Normal"><w:name w:val="Default Paragraph Font"/></w:style>"#;
    let d = craft_docx::read(&docx(&format!("{NORMALE}{character}"))).unwrap();
    assert_eq!(d.styles.get("Normal").unwrap().name, "Normal");
    assert_eq!(d.styles.resolve_char(Some("Normal"), &CharProps::default()).font, "Courier New");
    assert_eq!(d.styles.get("Normal0").unwrap().name, "Default Paragraph Font");
}

/// The styles are taken as the reader keeps them: a style defined again is its last definition,
/// and one with no id isn't kept, so neither takes `Normal` from the style with that id.
#[test]
fn the_default_is_taken_from_the_styles_as_they_are_kept() {
    let normal = r#"<w:style w:type="paragraph" w:styleId="Normal"><w:name w:val="Normal"/><w:rPr><w:rFonts w:ascii="Arial" w:hAnsi="Arial"/></w:rPr></w:style>"#;
    let body = |default: &str, font: &str| {
        format!(
            r#"<w:style w:type="paragraph"{default} w:styleId="Body"><w:name w:val="Body"/><w:rPr><w:rFonts w:ascii="{font}" w:hAnsi="{font}"/></w:rPr></w:style>"#
        )
    };
    let font = |d: &Document, id: &str| d.styles.resolve_char(Some(id), &CharProps::default()).font;
    // The default Body is defined again without the flag: no style but Normal is the default.
    let d = craft_docx::read(&docx(&format!(r#"{normal}{}{}"#, body(r#" w:default="1""#, "Courier New"), body("", "Times New Roman")))).unwrap();
    assert_eq!((font(&d, "Normal"), font(&d, "Body")), ("Arial".to_string(), "Times New Roman".to_string()));
    assert!(d.styles.get("Normal0").is_none());
    // Defined again with it, it is.
    let d = craft_docx::read(&docx(&format!(r#"{normal}{}{}"#, body("", "Times New Roman"), body(r#" w:default="1""#, "Courier New")))).unwrap();
    assert_eq!((font(&d, "Normal"), font(&d, "Normal0")), ("Courier New".to_string(), "Arial".to_string()));
    // A default with no id isn't kept.
    let no_id = r#"<w:style w:type="paragraph" w:default="1" w:styleId=""><w:name w:val="Nameless"/></w:style>"#;
    let d = craft_docx::read(&docx(&format!("{no_id}{normal}"))).unwrap();
    assert_eq!(font(&d, "Normal"), "Arial");
    assert!(d.styles.get("Normal0").is_none());
}
