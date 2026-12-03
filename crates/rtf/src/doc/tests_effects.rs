//! Character effects ([RTF 1.9.1] character formatting): underline kinds, double strikethrough, caps,
//! small caps, outline, shadow, emboss, engrave, character spacing and scale are read and written back.

use super::*;
use craft_wordmodel::props::{CharProps, Underline};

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
fn character_effects_survive_a_save() {
    let rtf = br"{\rtf1\ansi\pard {\caps\expndtw40\charscalex150 One} {\scaps\outl\shad Two} {\embo Three} {\impr Four} {\uldb Five} {\ulwave Six} {\striked Seven}\par}";
    let d = import(rtf).unwrap();
    let again = import(export(&d).as_bytes()).unwrap();
    let (a, b) = (d.body[0].as_para().unwrap(), again.body[0].as_para().unwrap());
    let one = props_at(a, "One");
    assert_eq!((one.caps, one.spacing.is_some(), one.scale.is_some()), (Some(true), true, true), "{one:?}");
    let two = props_at(a, "Two");
    assert_eq!((two.small_caps, two.outline, two.shadow), (Some(true), Some(true), Some(true)), "{two:?}");
    assert_eq!(props_at(a, "Three").emboss, Some(true));
    assert_eq!(props_at(a, "Four").engrave, Some(true));
    assert_eq!(props_at(a, "Five").underline, Some(Underline::Double));
    assert_eq!(props_at(a, "Six").underline, Some(Underline::Wave));
    assert_eq!(props_at(a, "Seven").double_strike, Some(true));
    assert_ne!(props_at(a, "One"), props_at(a, "Two"));
    for word in ["One", "Two", "Three", "Four", "Five", "Six", "Seven"] {
        assert_eq!(props_at(b, word), props_at(a, word), "{word}");
    }
}
