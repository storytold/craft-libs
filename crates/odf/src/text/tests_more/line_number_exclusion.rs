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

#[test]
fn a_parentless_style_keeps_the_default_style_numbering_over_standard() {
    let named = r#"<style:default-style style:family="paragraph"><style:paragraph-properties fo:orphans="2" fo:widows="2"/></style:default-style><style:style style:name="Standard" style:family="paragraph" style:class="text"><style:paragraph-properties text:number-lines="false"/></style:style><style:style style:name="Free" style:family="paragraph"><style:paragraph-properties fo:text-align="center"/></style:style>"#;
    let d = open("", named, r#"<text:p>Plain</text:p><text:p text:style-name="Free">Free</text:p>"#);
    assert_eq!(excluded(&d), [true, false], "a style with no parent inherits the default style, not Standard");
    assert_eq!(excluded(&import(&export(&d).unwrap()).unwrap()), [true, false], "and survives a save");
}

#[test]
fn a_style_based_on_none_stays_numbered_when_normal_excludes() {
    let mut d = Document::new();
    let styles = std::sync::Arc::make_mut(&mut d.styles);
    if let Some(st) = styles.get_mut("Normal") {
        st.para.suppress_line_numbers = Some(true);
    }
    styles.upsert(craft_wordmodel::styles::Style {
        id: "Verse".into(),
        name: "Verse".into(),
        kind: craft_wordmodel::styles::StyleKind::Paragraph,
        ..Default::default()
    });
    let mut verse = Paragraph::with_text("Verse", Default::default());
    verse.props = ParaProps { style: Some("Verse".into()), ..Default::default() };
    d.body = vec![para_block(Paragraph::with_text("Plain", Default::default())), para_block(verse)];
    d.last_section.line_numbers = Some(LineNumbering { count_by: 1, ..LineNumbering::default() });
    assert_eq!(excluded(&d), [true, false], "Normal's exclusion is not Verse's");
    let back = import(&export_model(&d).unwrap()).unwrap();
    assert_eq!(excluded(&back), [true, false], "and stays so after a save");
}

#[test]
fn two_styles_shown_as_one_heading_keep_their_own_numbering() {
    let named = r#"<style:style style:name="Heading_20_1" style:display-name="Heading 1" style:family="paragraph"><style:paragraph-properties text:number-lines="true"/></style:style><style:style style:name="Alt" style:display-name="Heading 1" style:family="paragraph"><style:paragraph-properties text:number-lines="false"/></style:style>"#;
    let d = open("", named, r#"<text:p text:style-name="Heading_20_1">Numbered</text:p><text:p text:style-name="Alt">Skipped</text:p>"#);
    assert_eq!(excluded(&d), [false, true], "Alt keeps its exclusion though Heading 1's look is Heading_20_1's");
    assert_eq!(excluded(&import(&export(&d).unwrap()).unwrap()), [false, true], "and survives a save");
}

#[test]
fn the_default_style_and_standard_disagreeing_keep_each_its_own_styles() {
    let named = r#"<style:default-style style:family="paragraph"><style:paragraph-properties text:number-lines="true"/></style:default-style><style:style style:name="Standard" style:family="paragraph" style:class="text"><style:paragraph-properties text:number-lines="false"/></style:style><style:style style:name="Free" style:family="paragraph"><style:paragraph-properties fo:text-align="center"/></style:style><style:style style:name="Under" style:family="paragraph" style:parent-style-name="Standard"><style:paragraph-properties fo:text-align="center"/></style:style>"#;
    let body = r#"<text:p>Plain</text:p><text:p text:style-name="Free">Free</text:p><text:p text:style-name="Under">Under</text:p>"#;
    let d = open("", named, body);
    assert_eq!(
        excluded(&d),
        [true, false, true],
        "Standard's exclusion for it and its styles, the default style's numbering for a style with no parent"
    );
    assert_eq!(excluded(&import(&export(&d).unwrap()).unwrap()), [true, false, true], "and survives a save");
}

#[test]
fn a_heading_style_based_on_none_stays_numbered_when_normal_excludes() {
    let mut d = Document::new();
    let styles = std::sync::Arc::make_mut(&mut d.styles);
    if let Some(st) = styles.get_mut("Normal") {
        st.para.suppress_line_numbers = Some(true);
    }
    if let Some(st) = styles.get_mut("Heading1") {
        st.based_on = None;
        st.para.suppress_line_numbers = None;
    }
    let mut heading = Paragraph::with_text("Heading", Default::default());
    heading.props = ParaProps { style: Some("Heading1".into()), ..Default::default() };
    d.body = vec![para_block(Paragraph::with_text("Plain", Default::default())), para_block(heading)];
    d.last_section.line_numbers = Some(LineNumbering { count_by: 1, ..LineNumbering::default() });
    assert_eq!(excluded(&d), [true, false], "Normal's exclusion is not the heading's");
    let bytes = export_model(&d).unwrap();
    assert!(styles_of(&bytes).contains(r#"style:display-name="Heading 1" style:family="paragraph""#));
    assert_eq!(excluded(&import(&bytes).unwrap()), [true, false], "and stays so after a save");
}

#[test]
fn a_heading_based_on_normal_keeps_its_exclusion() {
    let mut d = Document::new();
    let styles = std::sync::Arc::make_mut(&mut d.styles);
    if let Some(st) = styles.get_mut("Normal") {
        st.para.suppress_line_numbers = Some(true);
    }
    let mut heading = Paragraph::with_text("Heading", Default::default());
    heading.props = ParaProps { style: Some("Heading1".into()), ..Default::default() };
    d.body = vec![para_block(Paragraph::with_text("Plain", Default::default())), para_block(heading)];
    d.last_section.line_numbers = Some(LineNumbering { count_by: 1, ..LineNumbering::default() });
    assert_eq!(excluded(&d), [true, true]);
    assert_eq!(excluded(&import(&export_model(&d).unwrap()).unwrap()), [true, true]);
}

#[test]
fn a_style_under_a_second_heading_keeps_that_headings_numbering() {
    let named = r#"<style:style style:name="Heading_20_1" style:display-name="Heading 1" style:family="paragraph"><style:paragraph-properties text:number-lines="false"/></style:style><style:style style:name="Alt" style:display-name="Heading 1" style:family="paragraph"><style:paragraph-properties text:number-lines="true"/></style:style><style:style style:name="Child" style:family="paragraph" style:parent-style-name="Alt"><style:paragraph-properties fo:text-align="center"/></style:style><style:style style:name="Firm" style:family="paragraph" style:parent-style-name="Alt"><style:paragraph-properties text:number-lines="false"/></style:style>"#;
    let body = r#"<text:p text:style-name="Heading_20_1">Skipped</text:p><text:p text:style-name="Child">Numbered</text:p><text:p text:style-name="Firm">Own</text:p>"#;
    let d = open("", named, body);
    assert_eq!(excluded(&d), [true, false, true], "Child inherits Alt's numbering, Firm keeps its own exclusion");
    assert_eq!(excluded(&import(&export(&d).unwrap()).unwrap()), [true, false, true], "and survives a save");
}

#[test]
fn a_style_based_on_a_style_written_as_standard_keeps_its_numbering() {
    let mut d = Document::new();
    let styles = std::sync::Arc::make_mut(&mut d.styles);
    if let Some(st) = styles.get_mut("Normal") {
        st.para.suppress_line_numbers = Some(true);
    }
    // Based on a style the document doesn't have: written under Standard, it is not on Normal.
    styles.upsert(craft_wordmodel::styles::Style {
        id: "Verse".into(),
        name: "Verse".into(),
        kind: craft_wordmodel::styles::StyleKind::Paragraph,
        based_on: Some("Missing".into()),
        ..Default::default()
    });
    let mut verse = Paragraph::with_text("Verse", Default::default());
    verse.props = ParaProps { style: Some("Verse".into()), ..Default::default() };
    d.body = vec![para_block(Paragraph::with_text("Plain", Default::default())), para_block(verse)];
    d.last_section.line_numbers = Some(LineNumbering { count_by: 1, ..LineNumbering::default() });
    assert_eq!(excluded(&d), [true, false], "Normal's exclusion is not Verse's");
    assert_eq!(excluded(&import(&export_model(&d).unwrap()).unwrap()), [true, false], "and stays so after a save");
}

#[test]
fn a_parentless_heading_style_keeps_the_default_style_numbering_over_standard() {
    let named = r#"<style:default-style style:family="paragraph"><style:paragraph-properties fo:orphans="2" fo:widows="2"/></style:default-style><style:style style:name="Standard" style:family="paragraph" style:class="text"><style:paragraph-properties text:number-lines="false"/></style:style><style:style style:name="Heading_20_1" style:display-name="Heading 1" style:family="paragraph"><style:paragraph-properties fo:text-align="center"/></style:style>"#;
    let d = open("", named, r#"<text:p>Plain</text:p><text:h text:style-name="Heading_20_1" text:outline-level="1">Heading</text:h>"#);
    assert_eq!(excluded(&d), [true, false], "a heading style with no parent inherits the default style, not Standard");
    assert_eq!(excluded(&import(&export(&d).unwrap()).unwrap()), [true, false], "and survives a save");
    assert_eq!(excluded(&import(&export_model(&d).unwrap()).unwrap()), [true, false], "and one written from the model");
}

#[test]
fn a_parentless_automatic_style_keeps_the_default_style_numbering_over_standard() {
    let named = r#"<style:default-style style:family="paragraph"><style:paragraph-properties fo:orphans="2" fo:widows="2"/></style:default-style><style:style style:name="Standard" style:family="paragraph" style:class="text"><style:paragraph-properties text:number-lines="false"/></style:style>"#;
    let auto = r#"<style:style style:name="P1" style:family="paragraph"><style:paragraph-properties fo:text-align="center"/></style:style>"#;
    let d = open(auto, named, r#"<text:p>Plain</text:p><text:p text:style-name="P1">Free</text:p>"#);
    assert_eq!(excluded(&d), [true, false], "an automatic style with no parent inherits the default style, not Standard");
    assert_eq!(excluded(&import(&export(&d).unwrap()).unwrap()), [true, false], "and survives a save");
    assert_eq!(excluded(&import(&export_model(&d).unwrap()).unwrap()), [true, false], "and one written from the model");
}

#[test]
fn standard_takes_the_numbering_of_a_parent_it_names() {
    let named = r#"<style:style style:name="Base" style:family="paragraph"><style:paragraph-properties text:number-lines="false"/></style:style><style:style style:name="Standard" style:family="paragraph" style:parent-style-name="Base" style:class="text"><style:paragraph-properties fo:text-align="start"/></style:style>"#;
    let d = open("", named, r#"<text:p>Plain</text:p><text:p text:style-name="Standard">Standard</text:p>"#);
    assert_eq!(excluded(&d), [true, true], "Standard's exclusion comes from its parent");
    assert_eq!(excluded(&import(&export(&d).unwrap()).unwrap()), [true, true], "and survives a save");
}

#[test]
fn an_automatic_style_under_standard_keeps_its_exclusion_over_the_default_style() {
    let named = r#"<style:default-style style:family="paragraph"><style:paragraph-properties text:number-lines="true"/></style:default-style><style:style style:name="Standard" style:family="paragraph" style:class="text"><style:paragraph-properties text:number-lines="false"/></style:style>"#;
    let auto = r#"<style:style style:name="P1" style:family="paragraph" style:parent-style-name="Standard"><style:paragraph-properties fo:text-align="center"/></style:style>"#;
    let d = open(auto, named, r#"<text:p>Plain</text:p><text:p text:style-name="P1">Centred</text:p>"#);
    assert_eq!(excluded(&d), [true, true], "P1 inherits Standard's exclusion, not the default style's numbering");
    assert_eq!(excluded(&import(&export(&d).unwrap()).unwrap()), [true, true], "and survives a save");
    assert_eq!(excluded(&import(&export_model(&d).unwrap()).unwrap()), [true, true], "and one written from the model");
}

#[test]
fn a_heading_under_standard_keeps_standards_exclusion_when_standard_has_a_parentless_parent() {
    let named = r#"<style:default-style style:family="paragraph"><style:paragraph-properties text:number-lines="true"/></style:default-style><style:style style:name="Base" style:family="paragraph"><style:paragraph-properties fo:text-align="start"/></style:style><style:style style:name="Standard" style:family="paragraph" style:parent-style-name="Base" style:class="text"><style:paragraph-properties text:number-lines="false"/></style:style><style:style style:name="Heading_20_1" style:display-name="Heading 1" style:family="paragraph" style:parent-style-name="Standard"><style:paragraph-properties fo:text-align="center"/></style:style>"#;
    let body = r#"<text:p>Plain</text:p><text:h text:style-name="Heading_20_1" text:outline-level="1">Heading</text:h>"#;
    let d = open("", named, body);
    assert_eq!(excluded(&d), [true, true], "the heading inherits Standard's exclusion through its parent");
    assert_eq!(excluded(&import(&export(&d).unwrap()).unwrap()), [true, true], "and survives a save");
    assert_eq!(excluded(&import(&export_model(&d).unwrap()).unwrap()), [true, true], "and one written from the model");
}

#[test]
fn standards_exclusion_holds_over_a_numbered_parent_style() {
    let named = r#"<style:style style:name="Base" style:family="paragraph"><style:paragraph-properties text:number-lines="true"/></style:style><style:style style:name="Standard" style:family="paragraph" style:parent-style-name="Base" style:class="text"><style:paragraph-properties text:number-lines="false"/></style:style>"#;
    let auto = r#"<style:style style:name="P1" style:family="paragraph" style:parent-style-name="Standard"><style:paragraph-properties fo:text-align="center"/></style:style>"#;
    let body = r#"<text:p text:style-name="Base">Base</text:p><text:p text:style-name="Standard">Standard</text:p><text:p text:style-name="P1">Centred</text:p>"#;
    let d = open(auto, named, body);
    assert_eq!(excluded(&d), [false, true, true], "Standard's own exclusion wins over Base's numbering");
    assert_eq!(excluded(&import(&export(&d).unwrap()).unwrap()), [false, true, true], "and survives a save");
    assert_eq!(excluded(&import(&export_model(&d).unwrap()).unwrap()), [false, true, true], "and one written from the model");
}

#[test]
fn an_outline_level_heading_keeps_its_own_numbering_over_the_heading_style() {
    let named = r#"<style:default-style style:family="paragraph"><style:paragraph-properties text:number-lines="true"/></style:default-style><style:style style:name="Heading_20_1" style:display-name="Heading 1" style:family="paragraph"><style:paragraph-properties text:number-lines="false"/></style:style>"#;
    let auto = r#"<style:style style:name="P1" style:family="paragraph" style:default-outline-level="1"><style:paragraph-properties fo:text-align="center"/></style:style>"#;
    let body = r#"<text:p>Plain</text:p><text:p text:style-name="Heading_20_1">Skipped</text:p><text:p text:style-name="P1">Outline</text:p>"#;
    let d = open(auto, named, body);
    assert_eq!(excluded(&d), [false, true, false], "P1 takes the default style's numbering, not Heading 1's exclusion");
    assert_eq!(excluded(&import(&export(&d).unwrap()).unwrap()), [false, true, false], "and survives a save");
    assert_eq!(excluded(&import(&export_model(&d).unwrap()).unwrap()), [false, true, false], "and one written from the model");
}
