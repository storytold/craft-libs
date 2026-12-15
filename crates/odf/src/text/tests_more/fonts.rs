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

#[test]
fn a_run_in_a_code_paragraph_that_names_a_proportional_font_keeps_it() {
    let styles = format!(
        r#"<office:document-styles {NS_T}><office:styles><style:style style:name="Preformatted_20_Text" style:display-name="Preformatted Text" style:family="paragraph"><style:text-properties fo:font-family="'Fixed Face'" style:font-pitch="fixed"/></style:style></office:styles></office:document-styles>"#
    );
    let content = format!(
        r#"<office:document-content {NS_T}><office:automatic-styles><style:style style:name="T1" style:family="text"><style:text-properties fo:font-family="'Wide Sans'"/></style:style></office:automatic-styles><office:body><office:text><text:p text:style-name="Preformatted_20_Text">code <text:span text:style-name="T1">prose</text:span></text:p></office:text></office:body></office:document-content>"#
    );
    let doc = import(&package(&content, Some(&styles))).unwrap();
    let p = doc.body[0].as_para().unwrap();
    let font_of =
        |word: &str| p.run_ranges().find(|(r, _)| p.text.get(r.clone()).is_some_and(|t| t.contains(word))).and_then(|(_, c)| c.font.clone());
    assert_eq!(font_of("prose").as_deref(), Some("Wide Sans"), "the run's own font is read");
    assert_eq!(font_of("code"), None, "a run with no font of its own has the style's, not a direct font");
    // Written from the model alone, as after an edit, the font is still the run's.
    let saved = crate::text::tests::export_model(&doc).unwrap();
    assert!(crate::text::tests::entry(&saved, "content.xml").contains("Wide Sans"));
}

#[test]
fn a_deletion_inside_a_code_paragraph_keeps_the_font_a_run_names() {
    // The paragraph before it is formatted in the font the run names. The code paragraph's own
    // font is another, so the run's is its own and stays.
    let styles = format!(
        r#"<office:document-styles {NS_T}><office:styles><style:style style:name="Preformatted_20_Text" style:display-name="Preformatted Text" style:family="paragraph"><style:text-properties fo:font-family="'Fixed Face'" style:font-pitch="fixed"/></style:style></office:styles></office:document-styles>"#
    );
    let content = format!(
        r#"<office:document-content {NS_T} xmlns:dc="http://purl.org/dc/elements/1.1/"><office:automatic-styles><style:style style:name="P1" style:family="paragraph"><style:text-properties fo:font-family="'Wide Sans'"/></style:style><style:style style:name="T1" style:family="text"><style:text-properties fo:font-family="'Wide Sans'"/></style:style></office:automatic-styles><office:body><office:text><text:tracked-changes text:track-changes="true"><text:changed-region text:id="d1"><text:deletion><office:change-info><dc:creator>Ann</dc:creator><dc:date>2001-02-03T04:05:06</dc:date></office:change-info><text:p>gone</text:p><text:p>gone too</text:p></text:deletion></text:changed-region></text:tracked-changes><text:p text:style-name="P1">before</text:p><text:p text:style-name="Preformatted_20_Text">code <text:span text:style-name="T1">prose</text:span><text:change text:change-id="d1"/></text:p></office:text></office:body></office:document-content>"#
    );
    let doc = import(&package(&content, Some(&styles))).unwrap();
    let p = doc.body.iter().filter_map(|b| b.as_para()).find(|p| p.text.contains("prose")).unwrap();
    let font_of = p.run_ranges().find(|(r, _)| p.text.get(r.clone()).is_some_and(|t| t.contains("prose"))).and_then(|(_, c)| c.font.clone());
    assert_eq!(font_of.as_deref(), Some("Wide Sans"), "the run's own font is lost");
}
