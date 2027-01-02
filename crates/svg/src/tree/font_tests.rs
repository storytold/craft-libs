//! Text that uses several fonts, as `vendor/usvg` lays it out.
#![allow(clippy::unwrap_used, clippy::panic)]

use std::sync::atomic::{AtomicUsize, Ordering};

use usvg::{FallbackSelectionFn, FontResolver};

use super::{Limits, parse_text};

/// It has no combining acute accent and no `é`, so that `e` with the accent takes two glyphs.
const BARTLE: &[u8] = include_bytes!("../../../font-subset/tests/data/bbhbartle/BBHBartle-Regular.ttf");
/// It draws `e` with a combining acute accent as one glyph.
const ABEEZEE: &[u8] = include_bytes!("../../../font-subset/tests/data/abeezee/ABeeZee-Regular.ttf");
/// It has a combining inverted breve, and ABeeZee has none.
const UBUNTU: &[u8] = include_bytes!("../../../font-subset/tests/data/ubuntu/Ubuntu-Regular.ttf");
/// It draws a letter and its dots as two glyphs.
const ARABIC: &[u8] = include_bytes!("../../../ui-contract/tests/fonts/NotoSansArabic-test.ttf");
/// It draws the family emoji as three empty boxes without drawing the joiners.
const CJK: &[u8] = include_bytes!("../../../ui-contract/tests/fonts/NotoSansCJKsc-test.otf");

/// The font of a glyph and the characters it stands for. When several glyphs draw a character
/// together, one of them has the characters and the others have none.
type Drawn = (String, String);

fn no_fallback() -> FallbackSelectionFn<'static> {
    Box::new(|_, _, _| None)
}

/// The glyphs of each span of the only text in `content`.
fn glyphs(content: &str, select_fallback: FallbackSelectionFn<'_>) -> Vec<Vec<Drawn>> {
    let mut options = usvg::Options {
        font_resolver: FontResolver { select_font: FontResolver::default_font_selector(), select_fallback },
        ..usvg::Options::default()
    };
    for font in [BARTLE, ABEEZEE, UBUNTU, ARABIC, CJK] {
        options.fontdb_mut().load_font_data(font.to_vec());
    }
    let svg = format!(r#"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="100">{content}</svg>"#);
    let tree = parse_text(&svg, &Limits::default(), &options).unwrap();
    let Some(usvg::Node::Text(text)) = tree.root().children().first() else { panic!("the drawing has no text") };
    let family = |id| tree.fontdb().face(id).unwrap().families.first().unwrap().0.clone();
    text.layouted().iter().map(|span| span.positioned_glyphs.iter().map(|g| (family(g.font), g.text.clone())).collect()).collect()
}

fn span(glyphs: &[(&str, &str)]) -> Vec<Drawn> {
    glyphs.iter().map(|(font, text)| ((*font).to_owned(), (*text).to_owned())).collect()
}

/// A span whose font draws a character with fewer glyphs leaves the glyphs after it.
#[test]
fn a_character_with_fewer_glyphs_in_a_span_replaces_only_its_own() {
    let accent = r#"<tspan font-family="ABeeZee">e&#x301;</tspan>"#;
    let read = |text: &str| glyphs(&format!(r#"<text font-family="BBH Bartle">{text}</text>"#), no_fallback());
    let (x, e) = (span(&[("BBH Bartle", "x")]), span(&[("ABeeZee", "e\u{301}")]));
    assert_eq!(read(&format!("x{accent}")), [x.clone(), e.clone()]);
    let yz = span(&[("BBH Bartle", "y"), ("BBH Bartle", "z")]);
    assert_eq!(read(&format!("x{accent}yz")), [x, e, yz]);
}

#[test]
fn a_compound_emoji_in_a_span_replaces_only_its_own_glyphs() {
    let emoji = "👨‍👩‍👧";
    let cjk = "Noto Sans CJK SC";
    let text = format!(r#"<text font-family="BBH Bartle">x<tspan font-family="{cjk}">{emoji}</tspan>yz</text>"#);
    assert_eq!(
        glyphs(&text, no_fallback()),
        [span(&[("BBH Bartle", "x")]), span(&[(cjk, ""), (cjk, ""), (cjk, emoji)]), span(&[("BBH Bartle", "y"), ("BBH Bartle", "z")])]
    );
}

/// A span whose font draws a character with more glyphs keeps all of them, and no glyph is drawn
/// twice.
#[test]
fn a_character_with_more_glyphs_in_a_span_replaces_only_its_own() {
    let text = r#"<text font-family="ABeeZee">x<tspan font-family="BBH Bartle">e&#x301;a</tspan>yz</text>"#;
    assert_eq!(
        glyphs(text, no_fallback()),
        [
            span(&[("ABeeZee", "x")]),
            span(&[("BBH Bartle", ""), ("BBH Bartle", "e\u{301}"), ("BBH Bartle", "a")]),
            span(&[("ABeeZee", "y"), ("ABeeZee", "z")]),
        ]
    );
}

#[test]
fn a_ligature_uses_the_font_of_the_span_where_it_starts() {
    let text = r#"<text font-family="ABeeZee">x<tspan font-family="Ubuntu">ffi</tspan>y</text>"#;
    assert_eq!(glyphs(text, no_fallback()), [span(&[("ABeeZee", "x")]), span(&[("Ubuntu", "ffi")]), span(&[("ABeeZee", "y")])]);

    let text = r#"<text font-family="Ubuntu">x<tspan font-family="ABeeZee">ffi</tspan>y</text>"#;
    assert_eq!(
        glyphs(text, no_fallback()),
        [span(&[("Ubuntu", "x")]), span(&[("ABeeZee", "f"), ("ABeeZee", "f"), ("ABeeZee", "i")]), span(&[("Ubuntu", "y")])]
    );

    // The ligature starts before the tspan, so the middle span has no glyphs.
    let text = r#"<text font-family="Ubuntu">f<tspan font-family="ABeeZee">fi</tspan>y</text>"#;
    assert_eq!(glyphs(text, no_fallback()), [span(&[("Ubuntu", "ffi")]), Vec::new(), span(&[("Ubuntu", "y")])]);
}

/// In right-to-left text, the dot of a letter is drawn with the font of its span too.
#[test]
fn a_right_to_left_letter_in_a_span_keeps_its_glyphs() {
    let text = r#"<text font-family="BBH Bartle">a<tspan font-family="Noto Sans Arabic">&#x644;&#x627;&#x628;</tspan>b</text>"#;
    let arabic = "Noto Sans Arabic";
    assert_eq!(
        glyphs(text, no_fallback()),
        [
            span(&[("BBH Bartle", "a")]),
            span(&[(arabic, "\u{628}"), (arabic, ""), (arabic, "\u{627}"), (arabic, "\u{644}")]),
            span(&[("BBH Bartle", "b")]),
        ]
    );
}

/// A fallback font gives the characters it has, also when it draws them with another number of
/// glyphs and has no glyph for the rest of the text.
#[test]
fn a_fallback_font_gives_the_characters_it_has() {
    let read = |font: &str, text: &str| glyphs(&format!(r#"<text font-family="{font}">{text}</text>"#), FontResolver::default_fallback_selector());
    // No font here has the Thai letter.
    let rest = [("BBH Bartle", "a"), ("BBH Bartle", "\u{e01}")];
    assert_eq!(read("BBH Bartle", "e&#x301;a&#xe01;"), [span(&[&[("ABeeZee", "e\u{301}")], &rest[..]].concat())]);
    assert_eq!(read("BBH Bartle", "&#xe01;e&#x301;"), [span(&[("BBH Bartle", "\u{e01}"), ("ABeeZee", "e\u{301}")])]);
    // Both fonts draw this one with two glyphs. The letter comes from the font that has its accent.
    let accent = [("ABeeZee", ""), ("ABeeZee", "q\u{301}")];
    assert_eq!(read("BBH Bartle", "q&#x301;a&#xe01;"), [span(&[&accent[..], &rest[..]].concat())]);
    // ABeeZee has only the acute accent and Ubuntu only the breve, so each gives one glyph.
    let marks = "q\u{301}\u{311}";
    let one = [("BBH Bartle", ""), ("ABeeZee", ""), ("Ubuntu", marks)];
    assert_eq!(read("BBH Bartle", &format!("{marks}&#xe01;")), [span(&[&one[..], &rest[1..]].concat())]);
    // Ubuntu draws `ȩ` and an empty box, ABeeZee `é` and a cedilla. Their glyphs are not mixed.
    let marks = "e\u{301}\u{327}";
    let two = [("ABeeZee", ""), ("ABeeZee", marks), ("Ubuntu", "\u{e01}")];
    assert_eq!(read("Ubuntu", &format!("{marks}&#xe01;")), [span(&two)]);
    // ABeeZee has the grave accents and Ubuntu the breve. The breve that was there stays.
    let marks = "a\u{340}\u{300}\u{311}";
    assert_eq!(read("Ubuntu", marks), [span(&[("Ubuntu", ""), ("Ubuntu", ""), ("Ubuntu", ""), ("Ubuntu", marks)])]);
    // Both fonts draw `à` with one glyph, and only ABeeZee has the acute accent after it.
    let marks = "a\u{300}\u{301}\u{311}";
    assert_eq!(read("Ubuntu", marks), [span(&[("Ubuntu", ""), ("ABeeZee", ""), ("Ubuntu", marks)])]);
    let marks = "q\u{301}\u{311}";
    assert_eq!(read("Ubuntu", marks), [span(&[("Ubuntu", ""), ("ABeeZee", ""), ("Ubuntu", marks)])]);
}

/// The resolver is asked once for a character that no font has, and for 16 such characters at most.
#[test]
fn the_search_for_fallback_fonts_is_limited() {
    let calls = AtomicUsize::new(0);
    let asked = |text: &str| {
        calls.store(0, Ordering::Relaxed);
        let none: FallbackSelectionFn<'_> = Box::new(|_, _, _| {
            calls.fetch_add(1, Ordering::Relaxed);
            None
        });
        glyphs(&format!(r#"<text font-family="BBH Bartle">{text}</text>"#), none);
        calls.load(Ordering::Relaxed)
    };
    let private_use: String = ('\u{e000}'..'\u{e028}').collect();
    assert_eq!(asked(&private_use[..3 * 5].repeat(2)), 5);
    assert_eq!(asked(&private_use), 16);
}

/// A repeated fallback font ends the search for that character.
#[test]
fn a_fallback_font_is_tried_once() {
    let calls = AtomicUsize::new(0);
    let same: FallbackSelectionFn<'_> = Box::new(|_, _, fontdb| {
        assert!(calls.fetch_add(1, Ordering::Relaxed) < 3, "the resolver kept returning the same font");
        fontdb.faces().find(|f| f.families.first().is_some_and(|(name, _)| name == "ABeeZee")).map(|f| f.id)
    });
    assert_eq!(glyphs(r#"<text font-family="BBH Bartle">a&#xe01;</text>"#, same), [span(&[("BBH Bartle", "a"), ("BBH Bartle", "\u{e01}")])]);
    assert_eq!(calls.load(Ordering::Relaxed), 2);
}

#[test]
fn fallback_retries_the_same_character_when_a_font_fails_to_load() {
    let calls = AtomicUsize::new(0);
    let select_default = FontResolver::default_fallback_selector();
    let fallback: FallbackSelectionFn<'_> = Box::new(|c, used_fonts, fontdb| {
        assert!(calls.fetch_add(1, Ordering::Relaxed) < 2, "the resolver was asked more than twice");
        assert_eq!(c, 'é');
        let dummy = usvg::fontdb::ID::dummy();
        if used_fonts.contains(&dummy) { select_default(c, used_fonts, fontdb) } else { Some(dummy) }
    });
    assert_eq!(glyphs(r#"<text font-family="BBH Bartle">é</text>"#, fallback), [span(&[("ABeeZee", "é")])]);
    assert_eq!(calls.load(Ordering::Relaxed), 2);
}
