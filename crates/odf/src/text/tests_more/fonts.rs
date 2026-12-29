//! Font names (ODF 1.3 §16.23 `style:font-face`): `style:font-name` names a font face declared in
//! `office:font-face-decls`, whose `svg:font-family` is the font.

use crate::text::import;
use crate::text::tests::{NS_T, package};

const NS_SVG: &str = r#"xmlns:svg="urn:oasis:names:tc:opendocument:xmlns:svg-compatible:1.0""#;

fn fonts(decls: &str, props: &[&str], styles: Option<&str>) -> Vec<Option<String>> {
    let auto: String = props
        .iter()
        .enumerate()
        .map(|(i, p)| format!(r#"<style:style style:name="T{i}" style:family="text"><style:text-properties {p}/></style:style>"#))
        .collect();
    let body: String = (0..props.len()).map(|i| format!(r#"<text:span text:style-name="T{i}">s{i}</text:span>|"#)).collect();
    let content = format!(
        r#"<office:document-content {NS_T} {NS_SVG}><office:font-face-decls>{decls}</office:font-face-decls><office:automatic-styles>{auto}</office:automatic-styles><office:body><office:text><text:p>{body}</text:p></office:text></office:body></office:document-content>"#
    );
    let d = import(&package(&content, styles)).unwrap();
    let p = d.body[0].as_para().unwrap();
    p.run_ranges()
        .filter(|(r, _)| p.text.get(r.clone()).is_some_and(|t| t.trim_start_matches('|').starts_with('s')))
        .map(|(_, c)| c.font.clone())
        .collect()
}

#[test]
fn a_font_name_is_the_family_its_face_declares() {
    let decls = r#"<style:font-face style:name="FreeSans1" svg:font-family="FreeSans"/><style:font-face style:name="Serif" svg:font-family="&apos;Liberation Serif&apos;"/>"#;
    let got = fonts(decls, &[r#"style:font-name="FreeSans1""#, r#"style:font-name="Serif""#, r#"style:font-name="Undeclared Font""#], None);
    assert_eq!(got, [Some("FreeSans".into()), Some("Liberation Serif".into()), Some("Undeclared Font".into())]);
}

#[test]
fn faces_declared_in_styles_xml_count_too() {
    let styles = format!(
        r#"<office:document-styles {NS_T} {NS_SVG}><office:font-face-decls><style:font-face style:name="F2" svg:font-family="DejaVu Sans"/></office:font-face-decls></office:document-styles>"#
    );
    assert_eq!(fonts("", &[r#"style:font-name="F2""#], Some(&styles)), [Some("DejaVu Sans".into())]);
}

#[test]
fn a_symbol_font_is_declared_as_one() {
    // A check mark of Word's Symbol dialog beside a private-use character of an ordinary font.
    let mut d = craft_wordmodel::Document::new();
    let symbol = craft_wordmodel::props::CharProps { sym_font: Some("Wingdings".into()), ..Default::default() };
    let icon = craft_wordmodel::props::CharProps { font: Some("Icon Font".into()), ..Default::default() };
    let mut p = craft_wordmodel::Paragraph::with_text("\u{F0FC}", symbol);
    p.insert_text(p.text.len(), "\u{F0FC}", &icon).unwrap();
    d.body = vec![craft_wordmodel::para_block(p)];
    let saved = crate::text::export(&d).unwrap();
    let content = crate::text::tests::content_of(&saved);
    let face = |name: &str| {
        let at = content.find(&format!(r#"<style:font-face style:name="{name}""#)).expect(name);
        content[at..].split_once("/>").unwrap().0.contains(r#"style:font-charset="x-symbol""#)
    };
    assert_eq!((face("Wingdings"), face("Icon Font")), (true, false), "{content}");
}

#[test]
fn a_symbol_font_the_file_declares_as_ordinary_is_declared_as_one() {
    let content = format!(
        r#"<office:document-content {NS_T}><office:font-face-decls><style:font-face style:name="Wingdings" svg:font-family="Wingdings" style:font-adornments="Regular"/></office:font-face-decls><office:automatic-styles><style:style style:name="T1" style:family="text"><style:text-properties style:font-name="Wingdings"/></style:style></office:automatic-styles><office:body><office:text><text:p>a <text:span text:style-name="T1">b</text:span></text:p></office:text></office:body></office:document-content>"#
    );
    let mut d = import(&package(&content, None)).unwrap();
    let symbol = craft_wordmodel::props::CharProps { sym_font: Some("Wingdings".into()), ..Default::default() };
    d.body.push(craft_wordmodel::para_block(craft_wordmodel::Paragraph::with_text("\u{F0FC}", symbol)));
    let saved = crate::text::tests::content_of(&crate::text::export(&d).unwrap());
    let at = saved.find("<style:font-face ").unwrap();
    let face = saved[at..].split_once('>').unwrap().0;
    // As the file has it, and a symbol font.
    assert!(face.contains(r#"style:font-adornments="Regular""#) && face.contains(r#"style:font-charset="x-symbol""#), "{face}");
}

#[test]
fn hostile_font_faces_do_not_panic() {
    let many: String = (0..20_000).map(|i| format!(r#"<style:font-face style:name="F{i}" svg:font-family="X{i}"/>"#)).collect();
    let long = "n".repeat(10_000);
    let decls = format!(r#"{many}<style:font-face style:name="L" svg:font-family="{long}"/><style:font-face svg:font-family="nameless"/>"#);
    let got = fonts(&decls, &[r#"style:font-name="L""#, r#"style:font-name="F5""#], None);
    assert!(got[0].as_ref().is_none_or(|f| f.len() <= 256), "{:?}", got[0].as_ref().map(String::len));
}

#[test]
fn each_font_is_declared_with_its_kind() {
    // §16.21 `style:font-face`: a reader without the font picks a like one by its generic family
    // and pitch; each use names its declaration (`style:font-name`).
    let mut d = craft_wordmodel::Document::new();
    let mono = craft_wordmodel::props::CharProps { font: Some("Courier New".into()), ..Default::default() };
    let serif = craft_wordmodel::props::CharProps { font: Some("Georgia".into()), ..Default::default() };
    let mut p = craft_wordmodel::Paragraph::with_text("code", mono);
    let end = p.text.len();
    p.insert_text(end, " prose", &serif).unwrap();
    d.body = vec![craft_wordmodel::para_block(p)];
    let saved = crate::text::export(&d).unwrap();
    let content = crate::text::tests::content_of(&saved);
    let styles = crate::text::tests::entry(&saved, "styles.xml");
    assert!(content.contains(r#"<style:font-face style:name="Courier New" svg:font-family="'Courier New'" style:font-family-generic="modern" style:font-pitch="fixed"/>"#), "{content}");
    assert!(content.contains(r#"style:font-family-generic="roman""#));
    assert!(content.contains(r#"style:font-name="Georgia""#));
    // Declared before the styles that use them, in each part.
    assert!(content.find("<office:font-face-decls>") < content.find("<office:automatic-styles>"));
    assert!(styles.contains("<office:font-face-decls>") && styles.find("<office:font-face-decls>") < styles.find("<office:styles>"));
    // Read back the same.
    let back = crate::text::import(&saved).unwrap();
    let fonts: Vec<_> = back.body[0].as_para().unwrap().runs.iter().map(|r| r.props.font.clone()).collect();
    assert_eq!(fonts, [Some("Courier New".to_string()), Some("Georgia".to_string())]);
}
