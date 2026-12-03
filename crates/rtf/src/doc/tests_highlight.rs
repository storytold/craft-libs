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
