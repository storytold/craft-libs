//! A page-anchored frame that stands before a list in the text belongs to the list's first item in
//! the model. Written back it stands where it did, before the list: an item holds paragraphs and
//! lists, not frames.

use crate::text::tests::{NS_T, content_of, package};
use crate::text::{export, import};

fn sample() -> craft_wordmodel::Document {
    sample_in("{}")
}

/// The frame and the list inside `wrap`, where `{}` stands for them.
fn sample_in(wrap: &str) -> craft_wordmodel::Document {
    let frame = r#"<draw:frame draw:name="Badge" text:anchor-type="page" text:anchor-page-number="1" svg:x="1cm" svg:y="1cm" svg:width="2cm" svg:height="1cm"><draw:text-box><text:p>Badge</text:p></draw:text-box></draw:frame>"#;
    let list = r#"<text:list text:style-name="Steps"><text:list-item><text:p>Alpha</text:p></text:list-item><text:list-item><text:p>Beta</text:p></text:list-item></text:list>"#;
    let inner = wrap.replace("{}", &format!("{frame}{list}"));
    let content = format!(
        r#"<office:document-content {NS_T} xmlns:draw="urn:oasis:names:tc:opendocument:xmlns:drawing:1.0" xmlns:svg="urn:oasis:names:tc:opendocument:xmlns:svg-compatible:1.0"><office:automatic-styles><text:list-style style:name="Steps"><text:list-level-style-number text:level="1" style:num-format="1"/></text:list-style></office:automatic-styles><office:body><office:text>{inner}</office:text></office:body></office:document-content>"#
    );
    import(&package(&content, None)).unwrap()
}

/// The frame is written, and before the list rather than inside it.
fn assert_frame_before_the_list(saved: &str) {
    let (frame, list) = (saved.find("<draw:frame").expect("the frame is gone"), saved.find("<text:list ").expect("the list is gone"));
    assert!(frame < list && !saved[list..].contains("<draw:frame"), "the frame is not before the list: {saved}");
}

#[test]
fn a_frame_before_a_list_stays_before_it() {
    assert_frame_before_the_list(&content_of(&export(&sample()).unwrap()));
}

#[test]
fn a_frame_before_a_list_stays_before_it_when_another_item_is_edited() {
    let mut doc = sample();
    // The list is written from the model, its first item (which holds the frame) as read.
    let second = doc.body.iter().position(|b| b.as_para().is_some_and(|p| p.text == "Beta")).unwrap();
    doc.insert_text(&craft_wordmodel::Pos::body(second, 0), "Edited ", &Default::default()).unwrap();
    let saved = content_of(&export(&doc).unwrap());
    assert!(saved.contains("Edited Beta"), "{saved}");
    assert_frame_before_the_list(&saved);
}

#[test]
fn a_frame_before_a_list_stays_inside_the_section_that_holds_them() {
    let mut doc = sample_in(r#"<text:section text:name="Part">{}</text:section>"#);
    let second = doc.body.iter().position(|b| b.as_para().is_some_and(|p| p.text == "Beta")).unwrap();
    doc.insert_text(&craft_wordmodel::Pos::body(second, 0), "Edited ", &Default::default()).unwrap();
    let saved = content_of(&export(&doc).unwrap());
    let (open, close) =
        (saved.find("<text:section ").expect("the section is gone"), saved.find("</text:section>").expect("the section is not closed"));
    let frame = saved.find("<draw:frame").expect("the frame is gone");
    assert!(open < frame && frame < close, "the frame left its section: {saved}");
}
