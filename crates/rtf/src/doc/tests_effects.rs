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

#[test]
fn an_effect_in_a_note_survives_a_save() {
    let d = import(br"{\rtf1\ansi\pard Body{\footnote\pard {\caps Note}\par}\par}").unwrap();
    let saved = export(&d);
    assert!(saved.contains(r"\caps"), "the note's effect is gone: {saved}");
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
fn an_underline_kind_replaces_the_one_before_and_a_double_wave_survives_a_save() {
    let d = import(br"{\rtf1\ansi\pard {\uldb One}{\ululdbwave Two}{\uldb\ulhwave Three}\par}").unwrap();
    let again = import(export(&d).as_bytes()).unwrap();
    for d in [&d, &again] {
        let p = d.body[0].as_para().unwrap();
        assert_eq!(props_at(p, "One").underline, Some(Underline::Double));
        assert_eq!(props_at(p, "Two").underline, Some(Underline::DoubleWave));
        assert_eq!(props_at(p, "Three").underline, Some(Underline::Wave));
    }
}

#[test]
fn a_formatting_change_restores_the_effects_it_altered() {
    use craft_wordmodel::props::PropChange;
    use craft_wordmodel::{Revision, RevisionKind};
    // First run: was double underlined and capitalised, now single underlined. Second run: was
    // plain, now spaced out and double struck.
    let was = CharProps { underline: Some(Underline::Double), caps: Some(true), ..Default::default() };
    let now = CharProps { underline: Some(Underline::Single), fmt_change: PropChange::boxed(0, was), ..Default::default() };
    let plain = CharProps::default();
    let now2 = CharProps {
        spacing: Some(2.0),
        scale: Some(150.0),
        double_strike: Some(true),
        strike: Some(true),
        fmt_change: PropChange::boxed(0, plain),
        ..Default::default()
    };
    let mut p = craft_wordmodel::Paragraph::with_text("Alpha", now);
    p.push_text(" Beta", &now2);
    let mut doc = Document::new();
    doc.body = vec![craft_wordmodel::para_block(p)];
    doc.revisions = vec![Revision::new(RevisionKind::Format, "Ann", "2001-02-03T04:05:06Z")];
    let back = import(export(&doc).as_bytes()).unwrap();
    let para = back.body[0].as_para().unwrap();
    let old_of = |word: &str| props_at(para, word).fmt_change.as_deref().expect("change").old.clone();
    let alpha = old_of("Alpha");
    assert_eq!((alpha.underline, alpha.caps), (Some(Underline::Double), Some(true)), "{alpha:?}");
    let beta = old_of("Beta");
    assert!(beta.spacing.is_none_or(|v| v == 0.0) && beta.scale.is_none_or(|v| v == 100.0) && beta.double_strike != Some(true), "{beta:?}");
}

#[test]
fn a_single_strike_word_ends_a_double_strike() {
    let d = import(br"{\rtf1\ansi\pard {\striked One}{\strike0 Two}{\striked\strike Three}\par}").unwrap();
    let p = d.body[0].as_para().unwrap();
    assert_eq!(props_at(p, "One").double_strike, Some(true));
    assert_ne!(props_at(p, "Two").double_strike, Some(true));
    assert_ne!(props_at(p, "Three").double_strike, Some(true));
}
