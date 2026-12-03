//! A paragraph frame (`\pvpara`, `\phmrg`, `\posxr`, `\posy`, `\absw`, `\absh`, `\wraparound`...,
//! [RTF 1.9.1] positioned paragraphs) is read into the paragraph and written back.

use super::*;
use craft_wordmodel::props::TextFrame;

fn frames(d: &Document) -> Vec<Option<TextFrame>> {
    d.body.iter().filter_map(|b| b.as_para()).map(|p| p.props.frame.clone()).collect()
}

#[test]
fn a_paragraph_frame_survives_a_save() {
    let rtf = br"{\rtf1\ansi\pard\pvpg\phmrg\posxr\posy200\absw3000\absh-900\dxfrtext100\wraparound Framed\par\pard\pvmrg\phpg\posnegx40\posyb\absw2000\nowrap Second\par\pard Plain\par}";
    let d = import(rtf).unwrap();
    let read = frames(&d);
    let first = read[0].clone().expect("the first paragraph is a frame");
    assert_eq!((first.v_anchor.as_str(), first.h_anchor.as_str()), ("page", "margin"));
    assert_eq!(first.x_align.as_deref(), Some("right"));
    assert_eq!((first.w, first.h, first.h_exact), (Some(150.0), Some(45.0), true));
    assert!(first.y > 0.0 && first.h_space > 0.0, "{first:?}");
    let second = read[1].clone().expect("the second paragraph is a frame");
    assert!(second.x < 0.0 && second.y_align.as_deref() == Some("bottom"), "{second:?}");
    // A paragraph with no position or size word is no frame.
    assert_eq!(read[2], None);
    assert_eq!(frames(&import(export(&d).as_bytes()).unwrap()), read);
}
