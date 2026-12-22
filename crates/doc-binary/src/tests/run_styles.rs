//! Character styles on runs, and what a run's "as the style" and "the opposite of the style"
//! toggles are measured against.

use super::*;

const C_ISTD: u16 = 0x4A30;
const C_BOLD: u16 = 0x0835;
const C_ITALIC: u16 = 0x0836;
const C_CV: u16 = 0x6870;
const OPPOSITE: &[u8] = &[0x81];

/// Normal, a bold paragraph style, a bold and red character style, the default paragraph font and
/// a character style based on the bold one.
fn styles() -> Vec<(u8, u16, &'static str, Vec<u8>, Vec<u8>)> {
    vec![
        (1, 0x0FFF, "Normal", vec![], vec![]),
        (1, 0x0FFF, "Loud", vec![], grpprl(&[(C_BOLD, &[1])])),
        (2, 0x0FFF, "Strong Red", vec![], grpprl(&[(C_BOLD, &[1]), (C_CV, &[0xFF, 0, 0, 0])])),
        (2, 0x0FFF, "Default Paragraph Font", vec![], vec![]),
        (2, 2, "Slanted", vec![], grpprl(&[(C_ITALIC, &[1])])),
    ]
}

/// One paragraph "abc" in paragraph style `istd`, its "b" with the character sprms `prls`.
fn read_run(istd: u16, prls: &[(u16, &[u8])]) -> craft_wordmodel::Document {
    let spec = RichSpec {
        text: "abc\r",
        styles: styles(),
        fonts: vec!["Arial"],
        chpx_runs: vec![(0, vec![]), (1, grpprl(prls)), (2, vec![])],
        papx_entries: vec![(3, istd, Vec::new())],
    };
    read(&rich_doc(&spec)).expect("opens")
}

/// The character style of the "b" of [`read_run`], and whether it shows bold.
fn look(doc: &craft_wordmodel::Document) -> (Option<String>, bool) {
    let p = para0(doc);
    let props = p.props_of_char(1);
    (props.style.clone(), doc.styles.resolve_char(p.props.style.as_deref(), props).bold)
}

#[test]
fn a_run_keeps_its_character_style() {
    let doc = read_run(0, &[(C_ISTD, &[4, 0])]);
    let p = para0(&doc);
    let shown = doc.styles.resolve_char(p.props.style.as_deref(), p.props_of_char(1));
    assert_eq!(p.props_of_char(1).style.as_deref(), Some("Slanted"));
    assert!(shown.italic && shown.bold, "the style's own look and its base's");
    assert_eq!(shown.color, craft_wordmodel::props::TextColor::Rgb(craft_wordmodel::Rgb(255, 0, 0)));
    assert_eq!((p.props_of_char(0).style.clone(), p.props_of_char(2).style.clone()), (None, None));
    // No style: the default font, a paragraph style and an index past the stylesheet.
    for istd in [3u8, 1, 200] {
        assert_eq!(look(&read_run(0, &[(C_ISTD, &[istd, 0])])), (None, false), "{istd}");
    }
}

#[test]
fn a_toggle_can_be_the_opposite_of_the_style() {
    let strong = || Some("Strong Red".to_string());
    // Un-bolded in a bold paragraph style, and in a bold character style.
    assert_eq!(look(&read_run(1, &[(C_BOLD, OPPOSITE)])), (None, false));
    assert_eq!(look(&read_run(0, &[(C_ISTD, &[2, 0]), (C_BOLD, OPPOSITE)])), (strong(), false));
    // The two styles cancel out, so the opposite of them is bold.
    assert_eq!(look(&read_run(1, &[(C_ISTD, &[2, 0]), (C_BOLD, OPPOSITE)])), (strong(), true));
    // Of no style: bold.
    assert_eq!(look(&read_run(0, &[(C_BOLD, OPPOSITE)])), (None, true));
}
