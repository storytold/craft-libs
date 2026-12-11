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

/// A 1x1 PNG.
const PNG: &[u8] = &[
    0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0, 0, 0, 0x0D, 0x49, 0x48, 0x44, 0x52, 0, 0, 0, 1, 0, 0, 0, 1, 8, 6, 0, 0, 0, 0x1F, 0x15, 0xC4,
    0x89, 0, 0, 0, 0x0D, 0x49, 0x44, 0x41, 0x54, 0x78, 0xDA, 0x63, 0xFC, 0xCF, 0xC0, 0x50, 0x0F, 0, 0x04, 0x85, 0x01, 0x80, 0x84, 0xA9, 0x8C, 0x21,
    0, 0, 0, 0, 0x49, 0x45, 0x4E, 0x44, 0xAE, 0x42, 0x60, 0x82,
];

/// How many pictures of `d`'s body and parts are shown, and how many are hidden.
fn pictures(d: &Document) -> (usize, usize) {
    let mut paras: Vec<&craft_wordmodel::Paragraph> = d.body.iter().filter_map(|b| b.as_para()).collect();
    paras.extend(d.parts.values().flat_map(|p| p.blocks.iter().filter_map(|b| b.as_para())));
    let (mut shown, mut hidden) = (0, 0);
    for p in paras {
        for (at, _) in p.object_offsets().into_iter().zip(&p.objects).filter(|(_, o)| matches!(o, craft_wordmodel::para::InlineObject::Image { .. }))
        {
            if p.props_of_char(at).hidden == Some(true) {
                hidden += 1;
            } else {
                shown += 1;
            }
        }
    }
    (shown, hidden)
}

#[test]
fn a_hidden_picture_does_not_become_visible_through_a_save() {
    use craft_wordmodel::para::{InlineObject, NoteKind};
    let hid = CharProps { hidden: Some(true), ..Default::default() };
    let mut doc = Document::new();
    let key = doc.add_media(PNG.to_vec(), "png");
    let image = || InlineObject::Image {
        media: key.clone(),
        w: 20.0,
        h: 20.0,
        alt: String::new(),
        float: Default::default(),
        crop: [0.0; 4],
        fx: Default::default(),
        ole: None,
    };
    // A shown and a hidden picture, in the body and in a note.
    let mut note = craft_wordmodel::Paragraph::with_text("Note ", CharProps::default());
    note.push_object(image(), &hid);
    note.push_object(image(), &CharProps::default());
    let id = doc.add_part(craft_wordmodel::PartKind::Footnote, vec![craft_wordmodel::para_block(note)]);
    let mut p = craft_wordmodel::Paragraph::with_text("Body ", CharProps::default());
    p.push_object(image(), &hid);
    p.push_object(image(), &CharProps::default());
    p.push_object(InlineObject::NoteRef { kind: NoteKind::Footnote, id, custom: String::new() }, &CharProps::default());
    doc.body = vec![craft_wordmodel::para_block(p)];
    let (shown, _) = pictures(&back_of(&doc));
    assert_eq!(shown, 2, "a hidden picture is shown now");
}

fn back_of(doc: &Document) -> Document {
    import(export(doc).as_bytes()).unwrap()
}

#[test]
fn a_link_keeps_its_underline_kind_through_a_save() {
    let link = CharProps { link: Some("https://example.com/".into()), underline: Some(Underline::Double), ..Default::default() };
    let mut doc = Document::new();
    doc.body = vec![craft_wordmodel::para_block(craft_wordmodel::Paragraph::with_text("Linked", link))];
    let saved = export(&doc);
    assert!(saved.contains(r"\uldb"), "{saved}");
}

#[test]
fn a_character_styles_formatting_survives_a_save() {
    use craft_wordmodel::props::PropChange;
    use craft_wordmodel::styles::{Style, StyleKind};
    let mut doc = Document::new();
    Arc::make_mut(&mut doc.styles).styles.push(Style {
        id: "Loud".into(),
        name: "Loud".into(),
        kind: StyleKind::Character,
        chr: CharProps { bold: Some(true), caps: Some(true), ..Default::default() },
        ..Default::default()
    });
    doc.revisions = vec![craft_wordmodel::Revision::new(craft_wordmodel::RevisionKind::Format, "Alice", "2024-03-15T10:30:00Z")];
    let styled = CharProps { style: Some("Loud".into()), ..Default::default() };
    let changed = CharProps { italic: Some(true), fmt_change: PropChange::boxed(0, styled.clone()), ..Default::default() };
    let mut p = craft_wordmodel::Paragraph::with_text("One ", styled);
    p.insert_text(4, "Two", &changed).unwrap();
    doc.body = vec![craft_wordmodel::para_block(p)];
    let back = back_of(&doc);
    let p = back.body[0].as_para().unwrap();
    let one = props_at(p, "One");
    assert_eq!((one.bold, one.caps), (Some(true), Some(true)), "{one:?}");
    let old = props_at(p, "Two").fmt_change.expect("the change is kept").old.clone();
    assert_eq!((old.bold, old.caps), (Some(true), Some(true)), "{old:?}");
}

#[test]
fn a_hidden_field_and_a_hidden_phonetic_guide_stay_hidden_in_a_save() {
    use craft_wordmodel::para::InlineObject;
    let hid = CharProps { hidden: Some(true), ..Default::default() };
    let mut p = craft_wordmodel::Paragraph::with_text("Body ", CharProps::default());
    let field =
        InlineObject::Field { instr: "AUTHOR".into(), result: "Someone".into(), locked: false, dirty: false, code: false, form: String::new() };
    p.push_object(field, &hid);
    p.push_object(model::ruby_object("Base".into(), "guide".into(), 12.0), &hid);
    let mut doc = Document::new();
    doc.body = vec![craft_wordmodel::para_block(p)];
    let saved = export(&doc);
    for word in ["Someone", "Base"] {
        let at = saved.find(word).unwrap_or_else(|| panic!("{word} is gone: {saved}"));
        let group = saved[..at].rfind('{').unwrap();
        // The last of `\v` and `\v0` before the text counts: `\v0` shows it.
        let hidden = saved[group..at].split('\\').filter_map(|w| w.split_whitespace().next()).rfind(|w| matches!(*w, "v" | "v0"));
        assert_eq!(hidden, Some("v"), "{word} is not hidden: {saved}");
    }
}
