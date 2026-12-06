//! A HYPERLINK field with no result text ([MS-DOC] field characters 0x13, 0x14, 0x15) keeps its target.

use craft_wordmodel::para::InlineObject;

use super::{struct_doc, structured_spec};
use crate::read;

#[test]
fn a_link_with_no_text_stays_a_field_that_keeps_its_target() {
    let text = "A\u{13}HYPERLINK \\l \"Chapter\"\u{14}\u{15}B\r";
    let ccp = text.chars().count() as u32;
    let doc = read(&struct_doc(&structured_spec(text, ccp))).expect("opens");
    let p = doc.body.first().and_then(|b| b.as_para()).expect("a paragraph");
    assert_eq!(p.plain_text(), "AB");
    let fields: Vec<&str> =
        p.objects.iter().filter_map(|o| if let InlineObject::Field { instr, .. } = o { Some(instr.as_str()) } else { None }).collect();
    assert_eq!(fields.len(), 1, "{:?}", p.objects);
    assert!(fields[0].contains("Chapter"), "{fields:?}");
}
