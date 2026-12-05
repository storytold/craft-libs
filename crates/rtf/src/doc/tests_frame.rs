//! A paragraph frame (`\pvpara`, `\phmrg`, `\posxr`, `\posy`, `\absw`, `\absh`, `\wraparound`...,
//! [RTF 1.9.1] positioned paragraphs) is read into the paragraph and written back.

use super::*;
use craft_wordmodel::props::TextFrame;

fn frames(d: &Document) -> Vec<Option<TextFrame>> {
    d.body.iter().filter_map(|b| b.as_para()).map(|p| p.props.frame.clone()).collect()
}

#[test]
fn a_paragraph_frame_survives_a_save() {
    let rtf = br"{\rtf1\ansi\pard\pvpg\phmrg\posxr\posy200\absw3000\absh-900\dxfrtext100\wraparound Framed\par\pard\pvmrg\phpg\posnegx-40\posyb\absw2000\nowrap Second\par\pard Plain\par}";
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

#[test]
fn a_frame_in_a_note_survives_a_save() {
    let d = import(br"{\rtf1\ansi\pard Body{\footnote\pard\pvpg\phmrg\posx200\posy300\absw2000 Note\par}\par}").unwrap();
    let saved = export(&d);
    assert!(saved.contains(r"\posx200") && saved.contains(r"\absw2000"), "the note's frame is gone: {saved}");
}

#[test]
fn frame_words_keep_their_meaning_through_a_save() {
    let rtf = br"{\rtf1\ansi\pard\posx0\posy200 Default\par\pard\posx0\posyin Inside\par\pard\posx0\wraptight\wrapdefault Reset\par\pard\posx0\overlay Over\par\pard\posnegx-40\posnegy-60 Negative\par}";
    let d = import(rtf).unwrap();
    let read = frames(&d);
    let at = |i: usize| read[i].clone().unwrap_or_else(|| panic!("paragraph {i} is no frame"));
    assert_eq!(at(0).v_anchor, "margin", "the vertical anchor defaults to the margin");
    assert_eq!(at(1).y_align.as_deref(), Some("inside"));
    assert_eq!(at(2).wrap, "auto");
    assert_eq!(at(3).wrap, "none");
    assert!(at(4).x == -2.0 && at(4).y == -3.0, "{:?}", at(4));
    assert_eq!(frames(&import(export(&d).as_bytes()).unwrap()), read);
}

#[test]
fn an_inline_frame_is_not_a_frame_at_the_margin_offset_zero() {
    let rtf = br"{\rtf1\ansi\pard\posx0\posyil\absw2000 Inline\par\pard\pvmrg\posx0\posy0\absw2000 Zero\par}";
    let d = import(rtf).unwrap();
    let read = frames(&d);
    assert_ne!(read[0], read[1], "{read:?}");
    assert_eq!(frames(&import(export(&d).as_bytes()).unwrap()), read);
    let saved = export(&d);
    assert!(saved.contains(r"\posyil") && saved.contains(r"\posy0"), "{saved}");
}
