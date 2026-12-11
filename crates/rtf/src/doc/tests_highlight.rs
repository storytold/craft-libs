//! `\highlight` is the marker pen and `\chcbpat` character shading ([RTF 1.9.1] character
//! formatting): a pen colour stays a highlight and a shading stays a shading, through a save.

use super::*;
use craft_wordmodel::props::CharProps;

fn props_at(p: &craft_wordmodel::Paragraph, word: &str) -> CharProps {
    let at = p.text.find(word).expect("the word is in the text");
    let mut from = 0;
    for r in &p.runs {
        if at < from + r.len {
            return r.props.clone();
        }
        from += r.len;
    }
    CharProps::default()
}

#[test]
fn a_highlight_stays_a_highlight_and_a_shading_a_shading_through_a_save() {
    // Yellow is a colour of the pen's palette; the second is not.
    let rtf =
        br"{\rtf1\ansi{\colortbl;\red255\green255\blue0;\red200\green10\blue20;}\pard {\highlight1 Pen} {\chcbpat2 Shaded} {\highlight2 Odd}\par}";
    let d = import(rtf).unwrap();
    let again = import(export(&d).as_bytes()).unwrap();
    for d in [&d, &again] {
        let p = d.body[0].as_para().unwrap();
        let pen = props_at(p, "Pen");
        assert!(pen.highlight.is_some() && pen.shading.is_none(), "{pen:?}");
        let shaded = props_at(p, "Shaded");
        assert!(shaded.highlight.is_none() && shaded.shading.is_some(), "{shaded:?}");
        // A colour the pen does not have is a shading, whichever word named it.
        let odd = props_at(p, "Odd");
        assert!(odd.highlight.is_none() && odd.shading.is_some(), "{odd:?}");
    }
}

#[test]
fn a_highlight_in_a_note_stays_a_highlight_through_a_save() {
    let d = import(br"{\rtf1\ansi{\colortbl;\red255\green255\blue0;}\pard Body{\footnote\pard {\highlight1 Note}\par}\par}").unwrap();
    let saved = export(&d);
    assert!(saved.contains(r"\highlight"), "the note's highlight is a shading now: {saved}");
}

#[test]
fn hidden_text_stays_hidden_through_a_save() {
    use craft_wordmodel::props::CharProps;
    let para = craft_wordmodel::Paragraph::with_text("Secret", CharProps { hidden: Some(true), ..Default::default() });
    let mut doc = Document::new();
    doc.body = vec![craft_wordmodel::para_block(para)];
    let saved = export(&doc);
    assert!(!import(saved.as_bytes()).unwrap().plain_text(craft_wordmodel::StoryRef::Body).contains("Secret"), "{saved}");
}

#[test]
fn a_highlight_a_tracked_change_removed_comes_back_as_one() {
    use craft_wordmodel::props::{Highlight, PropChange};
    use craft_wordmodel::{Revision, RevisionKind};
    let old = CharProps { highlight: Some(Highlight::Yellow), ..Default::default() };
    let cp = CharProps { bold: Some(true), fmt_change: PropChange::boxed(0, old), ..Default::default() };
    let mut doc = Document::new();
    doc.body = vec![craft_wordmodel::para_block(craft_wordmodel::Paragraph::with_text("Text", cp))];
    doc.revisions = vec![Revision::new(RevisionKind::Format, "Ann", "2001-02-03T04:05:06Z")];
    let saved = export(&doc);
    let old_group = &saved[saved.find(r"\oldcprops").expect("old properties")..];
    let old_group = &old_group[..old_group.find('}').unwrap()];
    assert!(old_group.contains(r"\highlight") && !old_group.contains(r"\chcbpat"), "{old_group}");
    let back = import(saved.as_bytes()).unwrap();
    let cp = back.body[0].as_para().unwrap().props_of_char(0);
    let old = &cp.fmt_change.as_deref().expect("change").old;
    assert!(old.highlight.is_some() && old.shading.is_none(), "{old:?}");
}

/// A document with a character style `Strong Mark` (bold, yellow pen) and `run` in its one paragraph.
fn with_character_style(run: CharProps) -> Document {
    use craft_wordmodel::props::Highlight;
    use craft_wordmodel::styles::{Style, StyleKind};
    let mut doc = Document::new();
    Arc::make_mut(&mut doc.styles).styles.push(Style {
        id: "StrongMark".into(),
        name: "Strong Mark".into(),
        kind: StyleKind::Character,
        chr: CharProps { bold: Some(true), highlight: Some(Highlight::Yellow), ..Default::default() },
        ..Default::default()
    });
    doc.revisions = vec![craft_wordmodel::Revision::new(craft_wordmodel::RevisionKind::Format, "Alice", "2024-03-15T10:30:00Z")];
    doc.body = vec![craft_wordmodel::para_block(craft_wordmodel::Paragraph::with_text("Word", run))];
    doc
}

#[test]
fn a_character_styles_formatting_survives_a_save() {
    use craft_wordmodel::props::Highlight;
    let doc = with_character_style(CharProps { style: Some("StrongMark".into()), ..Default::default() });
    let back = import(export(&doc).as_bytes()).unwrap();
    let props = props_at(back.body[0].as_para().unwrap(), "Word");
    assert_eq!((props.bold, props.highlight), (Some(true), Some(Highlight::Yellow)), "{props:?}");
}

#[test]
fn a_tracked_change_keeps_the_formatting_its_old_character_style_gave() {
    use craft_wordmodel::props::{Highlight, PropChange};
    let old = CharProps { style: Some("StrongMark".into()), ..Default::default() };
    let doc = with_character_style(CharProps { italic: Some(true), fmt_change: PropChange::boxed(0, old), ..Default::default() });
    let back = import(export(&doc).as_bytes()).unwrap();
    let old = props_at(back.body[0].as_para().unwrap(), "Word").fmt_change.expect("the change is kept").old.clone();
    assert_eq!((old.bold, old.highlight), (Some(true), Some(Highlight::Yellow)), "{old:?}");
}
