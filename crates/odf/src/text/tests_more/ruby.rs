//! Ruby (ODF 1.3 §6.4 `text:ruby`: a base text with ruby text over it, furigana or pinyin) read as
//! WordCraft's Phonetic Guide and written back as ODF ruby.

use crate::text::tests::{NS_T, content_of, package};
use crate::text::{export, import};
use craft_wordmodel::para::InlineObject;

fn open(p: &str) -> craft_wordmodel::Document {
    let content = format!(
        r#"<office:document-content {NS_T}><office:automatic-styles><style:style style:name="Ru1" style:family="ruby"><style:ruby-properties style:ruby-position="above" style:ruby-align="center"/></style:style></office:automatic-styles><office:body><office:text>{p}</office:text></office:body></office:document-content>"#
    );
    import(&package(&content, None)).unwrap()
}

/// Each ruby: (base, ruby text), and the paragraph's text.
fn rubies(d: &craft_wordmodel::Document) -> (Vec<(String, String)>, String) {
    let p = d.body.iter().find_map(|b| b.as_para()).unwrap();
    let r = p
        .objects
        .iter()
        .filter_map(|o| if let InlineObject::Ruby { base, ruby, .. } = o { Some((base.clone(), ruby.clone())) } else { None })
        .collect();
    (r, p.text.replace(craft_wordmodel::para::OBJ, "[R]"))
}

#[test]
fn ruby_is_read_as_a_phonetic_guide_and_written_back() {
    let d = open(
        r#"<text:p>Ruby: <text:ruby text:style-name="Ru1"><text:ruby-base>漢字</text:ruby-base><text:ruby-text>かんじ</text:ruby-text></text:ruby> after.</text:p>"#,
    );
    assert_eq!(rubies(&d), (vec![("漢字".to_string(), "かんじ".to_string())], "Ruby: [R] after.".to_string()));
    let c = content_of(&export(&d).unwrap());
    assert!(c.contains("<text:ruby-base>漢字</text:ruby-base><text:ruby-text>かんじ</text:ruby-text></text:ruby>"), "{c}");
    assert!(c.contains(r#"style:family="ruby"><style:ruby-properties style:ruby-position="above""#), "{c}");
    assert_eq!(rubies(&import(&export(&d).unwrap()).unwrap()).0, vec![("漢字".to_string(), "かんじ".to_string())]);
}

#[test]
fn ruby_without_a_reading_or_a_base_is_its_text() {
    let d = open(r#"<text:p><text:ruby><text:ruby-base>漢字</text:ruby-base><text:ruby-text/></text:ruby>!</text:p>"#);
    assert_eq!(rubies(&d), (Vec::new(), "漢字!".to_string()));
    let d = open(
        r#"<text:p><text:ruby><text:ruby-base><text:span>基</text:span>本</text:ruby-base><text:ruby-text>きほん</text:ruby-text></text:ruby></text:p>"#,
    );
    assert_eq!(rubies(&d).0, vec![("基本".to_string(), "きほん".to_string())]);
}

#[test]
fn a_guide_covers_the_whole_displayed_base_with_or_without_a_field() {
    let field = |hidden| {
        format!(r#"<text:hidden-text text:is-hidden="{hidden}" text:condition="a &lt; b" text:string-value="near">unused</text:hidden-text>"#)
    };
    let pair =
        |part: &str| format!(r#"<text:ruby><text:ruby-base>{part}</text:ruby-base><text:ruby-text>meeting point</text:ruby-text></text:ruby>"#);
    let mut d = open(&format!(
        "<text:p>{} {} {} {}</text:p>",
        pair("Eastgate"),
        pair("<text:span>East</text:span>gate"),
        pair(&format!("East{}gate", field(true))),
        pair(&format!("East{}gate", field(false)))
    ));
    for _ in 0..2 {
        let (guides, text) = rubies(&d);
        assert_eq!(guides, ["Eastgate", "Eastgate", "Eastgate", "Eastneargate"].map(|s| (s.to_string(), "meeting point".to_string())));
        assert!(!text.contains("gate"));
        d.kept.clear();
        let p = d.para_mut(craft_wordmodel::StoryRef::Body, &craft_wordmodel::Path::top(0)).unwrap();
        p.format(0, p.text.len(), &|f| f.italic = Some(true)).unwrap();
        let bytes = export(&d).unwrap();
        let xml = content_of(&bytes);
        let root = craft_xml::Options::default().strict().parse(xml.as_bytes()).unwrap();
        let bases: Vec<_> = root.find_all("text:ruby-base").collect();
        assert_eq!(bases.len(), 4);
        for (base, flag) in bases[2..].iter().zip(["true", "false"]) {
            let inner = base.find("text:hidden-text").unwrap();
            assert_eq!(inner.attr("text:condition"), Some("a < b"));
            assert_eq!(inner.attr("text:is-hidden"), Some(flag));
            assert_eq!(inner.attr("text:string-value"), Some("near"));
            assert_eq!(base.deep_text(), "Eastneargate");
        }
        d = import(&bytes).unwrap();
    }
}

#[test]
fn a_paragraph_marker_inside_a_guide_can_hide_more_than_the_base() {
    let mut d = open(
        r#"<text:p>First<text:ruby><text:ruby-base><text:hidden-text text:condition="x" text:is-hidden="true">East</text:hidden-text><text:hidden-paragraph text:condition="y" text:is-hidden="true"/></text:ruby-base><text:ruby-text>guide</text:ruby-text></text:ruby></text:p>"#,
    );
    let p = d.body[0].as_para().unwrap();
    assert!(p.mark.hidden == Some(true) && p.runs.iter().all(|r| r.props.hidden == Some(true)));
    d.kept.clear();
    let xml = String::from_utf8(crate::text::export_flat(&d).unwrap()).unwrap();
    let shown = crate::text::import_flat(xml.replace(r#"text:is-hidden="true""#, r#"text:is-hidden="false""#).as_bytes()).unwrap();
    let p = shown.body[0].as_para().unwrap();
    assert_eq!(p.plain_text(), "FirstEast");
    assert!(p.mark.hidden != Some(true) && p.runs.iter().all(|r| r.props.hidden != Some(true)));
}

#[test]
fn a_field_in_a_guide_keeps_a_second_reason_for_hiding() {
    let xml = format!(
        r#"<office:document-content {NS_T}><office:automatic-styles>
        <style:style style:name="T1" style:family="text"><style:text-properties text:display="none"/></style:style>
        </office:automatic-styles><office:body><office:text>
        <text:p><text:ruby><text:ruby-base>A<text:span text:style-name="T1"><text:hidden-text text:condition="x" text:is-hidden="false">B</text:hidden-text></text:span>C</text:ruby-base><text:ruby-text>guide</text:ruby-text></text:ruby></text:p>
        </office:text></office:body></office:document-content>"#
    );
    let mut d = import(&package(&xml, None)).unwrap();
    for _ in 0..2 {
        assert_eq!(rubies(&d).0, [("AC".to_string(), "guide".to_string())]);
        d.kept.clear();
        let bytes = export(&d).unwrap();
        let content = content_of(&bytes);
        let root = craft_xml::Options::default().strict().parse(content.as_bytes()).unwrap();
        let field = root.find("text:ruby-base").unwrap().find("text:hidden-text").unwrap();
        assert_eq!((field.attr("text:is-hidden"), field.text().as_ref()), (Some("false"), "B"));
        d = import(&bytes).unwrap();
    }
}
