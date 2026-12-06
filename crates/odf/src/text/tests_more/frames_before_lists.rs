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

#[test]
fn a_frame_before_a_list_stays_before_it_when_its_first_item_is_edited() {
    let mut doc = sample();
    let first = doc.body.iter().position(|b| b.as_para().is_some_and(|p| p.text.contains("Alpha"))).unwrap();
    // The frame is an object at the start of the item's text: edit after it.
    let at = doc.body[first].as_para().and_then(|p| p.text.find("Alpha")).unwrap();
    doc.insert_text(&craft_wordmodel::Pos::body(first, at), "Edited ", &Default::default()).unwrap();
    let saved = content_of(&export(&doc).unwrap());
    assert!(saved.contains("Edited Alpha"), "{saved}");
    assert_frame_before_the_list(&saved);
    assert_eq!(saved.matches("<draw:frame").count(), 1, "the frame is written once: {saved}");
}

#[test]
fn a_frame_before_a_list_is_written_once_when_the_page_setup_is_not_as_read() {
    // The list's first item starts a page style; with the page setup changed no markup kept as
    // read is written for it, so the item comes from the model, which holds the frame too.
    let styles = format!(
        r#"<office:document-styles {NS_T}><office:styles><style:style style:name="Opening" style:family="paragraph" style:master-page-name="First"/></office:styles><office:automatic-styles><style:page-layout style:name="pm1"><style:page-layout-properties fo:page-width="8.5in" fo:page-height="11in"/></style:page-layout></office:automatic-styles><office:master-styles><style:master-page style:name="Standard" style:page-layout-name="pm1"/><style:master-page style:name="First" style:page-layout-name="pm1" style:next-style-name="Standard"/></office:master-styles></office:document-styles>"#
    );
    let frame = r#"<draw:frame draw:name="Badge" text:anchor-type="page" text:anchor-page-number="1" svg:x="1cm" svg:y="1cm" svg:width="2cm" svg:height="1cm"><draw:text-box><text:p>Badge</text:p></draw:text-box></draw:frame>"#;
    let list = r#"<text:list text:style-name="Steps"><text:list-item>
<text:p text:style-name="Opening">Alpha</text:p></text:list-item><text:list-item><text:p>Beta</text:p></text:list-item></text:list>"#;
    let content = format!(
        r#"<office:document-content {NS_T} xmlns:draw="urn:oasis:names:tc:opendocument:xmlns:drawing:1.0" xmlns:svg="urn:oasis:names:tc:opendocument:xmlns:svg-compatible:1.0"><office:automatic-styles><text:list-style style:name="Steps"><text:list-level-style-number text:level="1" style:num-format="1"/></text:list-style></office:automatic-styles><office:body><office:text>{frame}{list}</office:text></office:body></office:document-content>"#
    );
    let mut doc = import(&package(&content, Some(&styles))).unwrap();
    doc.last_section.page_w += 10.0;
    let saved = content_of(&export(&doc).unwrap());
    assert!(saved.contains("Alpha"), "{saved}");
    assert_frame_before_the_list(&saved);
    assert_eq!(saved.matches("<draw:frame").count(), 1, "the frame is written once: {saved}");
}

#[test]
fn a_page_start_stays_on_the_list_after_an_edited_frame() {
    use craft_wordmodel::{Path, Pos, StoryRef, para::InlineObject};
    let mut doc = sample();
    // Page numbering starts at 3 here, and the edited text box is written from the model.
    doc.last_section.page_num_start = Some(3);
    let story = doc.body.iter().filter_map(|b| b.as_para()).flat_map(|p| p.objects.iter());
    let story = story.filter_map(|o| if let InlineObject::Shape { story, .. } = o { *story } else { None }).next().expect("the text box");
    doc.insert_text(&Pos { story: StoryRef::Part(story), path: Path::top(0), off: 0 }, "Edited ", &Default::default()).unwrap();
    let saved = content_of(&export(&doc).unwrap());
    assert!(saved.contains("Edited Badge"), "{saved}");
    assert_frame_before_the_list(&saved);
    // The attributes of the style of the paragraph that holds `text`.
    let style_of = |text: &str| {
        let before = &saved[..saved.find(text).unwrap()];
        let name = before.rsplit_once("<text:p text:style-name=\"").and_then(|(_, s)| s.split('"').next()).unwrap_or_default();
        saved.split_once(&format!("<style:style style:name=\"{name}\"")).map_or("", |(_, s)| s.split("</style:style>").next().unwrap_or(s))
    };
    assert!(style_of("Alpha").contains("style:master-page-name"), "the list lost its page start: {saved}");
    assert!(!style_of("Edited Badge").contains("style:master-page-name"), "the text box took the page start: {saved}");
}

#[test]
fn a_frame_inside_the_first_item_is_written_once_when_another_item_is_edited() {
    let frame = r#"<draw:frame draw:name="Badge" text:anchor-type="page" text:anchor-page-number="1" svg:x="1cm" svg:y="1cm" svg:width="2cm" svg:height="1cm"><draw:text-box><text:p>Badge</text:p></draw:text-box></draw:frame>"#;
    let content = format!(
        r#"<office:document-content {NS_T} xmlns:draw="urn:oasis:names:tc:opendocument:xmlns:drawing:1.0" xmlns:svg="urn:oasis:names:tc:opendocument:xmlns:svg-compatible:1.0"><office:automatic-styles><text:list-style style:name="Steps"><text:list-level-style-number text:level="1" style:num-format="1"/></text:list-style></office:automatic-styles><office:body><office:text><text:list text:style-name="Steps"><text:list-item><text:p>{frame}Alpha</text:p></text:list-item><text:list-item><text:p>Beta</text:p></text:list-item></text:list></office:text></office:body></office:document-content>"#
    );
    let mut doc = import(&package(&content, None)).unwrap();
    let second = doc.body.iter().position(|b| b.as_para().is_some_and(|p| p.text == "Beta")).unwrap();
    doc.insert_text(&craft_wordmodel::Pos::body(second, 0), "Edited ", &Default::default()).unwrap();
    let saved = content_of(&export(&doc).unwrap());
    assert!(saved.contains("Alpha") && saved.contains("Edited Beta"), "{saved}");
    assert_eq!(saved.matches("<draw:frame").count(), 1, "the frame is written once: {saved}");
    // With the page numbering changed too, the item is written from the model.
    doc.last_section.page_num_start = Some(3);
    let saved = content_of(&export(&doc).unwrap());
    assert_eq!(saved.matches("<draw:frame").count(), 1, "the frame is written once: {saved}");
}
