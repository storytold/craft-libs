//! Paragraphs left out of line numbering (ODF 1.3 §20.316 `text:number-lines` on
//! `style:paragraph-properties`), read into and written from the paragraph's
//! `suppress_line_numbers`. storytold/wordcraft#7277.

use crate::text::tests::{NS_T, content_of, export_model, package, styles_of};
use crate::text::{export, import};
use craft_wordmodel::props::ParaProps;
use craft_wordmodel::section::{LineNumberRestart, LineNumbering};
use craft_wordmodel::{Document, Paragraph, para_block};

fn excluded(d: &Document) -> Vec<bool> {
    d.body.iter().filter_map(|b| b.as_para()).map(|p| d.styles.resolve_para(&p.props).suppress_line_numbers).collect()
}

fn own(d: &Document) -> Vec<Option<bool>> {
    d.body.iter().filter_map(|b| b.as_para()).map(|p| p.props.suppress_line_numbers).collect()
}

const STYLES: &str = r#"<text:linenumbering-configuration text:number-lines="true" text:increment="3" style:num-format="1" text:number-position="left" text:restart-on-page="false"/>"#;

fn open(auto: &str, named: &str, body: &str) -> Document {
    let styles = format!(r#"<office:document-styles {NS_T}><office:styles>{STYLES}{named}</office:styles></office:document-styles>"#);
    let content = format!(
        r#"<office:document-content {NS_T}><office:automatic-styles>{auto}</office:automatic-styles><office:body><office:text>{body}</office:text></office:body></office:document-content>"#
    );
    import(&package(&content, Some(&styles))).unwrap()
}

#[test]
fn an_excluded_paragraph_opens_excluded() {
    let auto = r#"<style:style style:name="P1" style:family="paragraph" style:parent-style-name="Standard"><style:paragraph-properties text:number-lines="false"/></style:style>"#;
    let d = open(auto, "", r#"<text:p>Numbered</text:p><text:p text:style-name="P1">Skipped</text:p>"#);
    assert_eq!(own(&d), [None, Some(true)]);
}

#[test]
fn a_style_that_excludes_its_paragraphs_opens_so() {
    let named = r#"<style:style style:name="Verse" style:family="paragraph" style:parent-style-name="Standard"><style:paragraph-properties text:number-lines="false"/></style:style>"#;
    let d = open("", named, r#"<text:p>Numbered</text:p><text:p text:style-name="Verse">Skipped</text:p>"#);
    assert_eq!(excluded(&d), [false, true], "through its style");
}

#[test]
fn an_exclusion_inherited_from_standard_opens_and_saves_so() {
    let named = r#"<style:style style:name="Standard" style:family="paragraph" style:class="text"><style:paragraph-properties text:number-lines="false"/></style:style>"#;
    let auto = r#"<style:style style:name="P1" style:family="paragraph" style:parent-style-name="Standard"><style:paragraph-properties fo:text-align="center"/></style:style><style:style style:name="P2" style:family="paragraph" style:parent-style-name="Standard"><style:paragraph-properties text:number-lines="true"/></style:style>"#;
    let body = r#"<text:p>Plain</text:p><text:p text:style-name="P1">Centred</text:p><text:p text:style-name="P2">Numbered</text:p>"#;
    let d = open(auto, named, body);
    assert_eq!(excluded(&d), [true, true, false], "Standard's exclusion holds unless a paragraph's own style says otherwise");
    assert_eq!(excluded(&import(&export(&d).unwrap()).unwrap()), [true, true, false], "and survives a save");
}

#[test]
fn an_excluded_paragraph_saves_excluded() {
    let mut d = Document::new();
    let mut skipped = Paragraph::with_text("Skipped", Default::default());
    skipped.props = ParaProps { suppress_line_numbers: Some(true), ..Default::default() };
    d.body = vec![para_block(Paragraph::with_text("Numbered", Default::default())), para_block(skipped)];
    d.last_section.line_numbers = Some(LineNumbering { count_by: 3, start: 1, distance: 0.0, restart: LineNumberRestart::Continuous });
    let bytes = export_model(&d).unwrap();
    assert!(content_of(&bytes).contains(r#"text:number-lines="false""#), "the exclusion is written");
    let back = import(&bytes).unwrap();
    assert_eq!(own(&back), [None, Some(true)]);
    assert_eq!(back.last_section.line_numbers.as_ref().map(|l| l.count_by), Some(3));
    // Saved again (as after an edit), it stays.
    assert_eq!(own(&import(&export(&back).unwrap()).unwrap()), [None, Some(true)]);
}

#[test]
fn a_style_that_excludes_its_paragraphs_saves_so() {
    let mut d = Document::new();
    let mut p = Paragraph::with_text("Skipped", Default::default());
    p.props = ParaProps { style: Some("Quote".into()), ..Default::default() };
    d.body = vec![para_block(p)];
    if let Some(st) = std::sync::Arc::make_mut(&mut d.styles).get_mut("Quote") {
        st.para.suppress_line_numbers = Some(true);
    }
    d.last_section.line_numbers = Some(LineNumbering { count_by: 1, ..LineNumbering::default() });
    let bytes = export_model(&d).unwrap();
    assert!(styles_of(&bytes).contains(r#"text:number-lines="false""#), "the style's exclusion is written");
    assert_eq!(excluded(&import(&bytes).unwrap()), [true]);
}
