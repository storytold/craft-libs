//! Character styles on runs, and what a run's "as the style" and "the opposite of the style"
//! toggles are measured against.

use super::*;

const C_ISTD: u16 = 0x4A30;
const C_BOLD: u16 = 0x0835;
const C_ITALIC: u16 = 0x0836;
const C_HIGHLIGHT: u16 = 0x2A0C;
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

/// A character style, or none, starts from the paragraph's own look: what the run stated before it
/// is gone, but for its highlight.
#[test]
fn a_new_character_style_drops_earlier_formatting() {
    let strong = || Some("Strong Red".to_string());
    let restyled = [(C_ISTD, &[2u8, 0][..]), (C_BOLD, OPPOSITE), (C_HIGHLIGHT, &[7]), (C_ISTD, &[2, 0])];
    let doc = read_run(0, &restyled);
    assert_eq!(look(&doc), (strong(), true));
    assert!(para0(&doc).props_of_char(1).highlight.is_some());

    let spec = RichSpec {
        text: "abc\r",
        styles: styles(),
        fonts: vec!["Arial"],
        chpx_runs: vec![(0, grpprl(&[(C_ISTD, &[2, 0]), (C_ITALIC, &[1])]))],
        papx_entries: vec![(3, 0, Vec::new())],
    };
    // A piece's sprmCPlain (isprm 0x53) after the run's own formatting.
    let doc = read(&rich_doc_with(&spec, &RichExtra { prm: 0x53 << 1, ..Default::default() })).expect("opens");
    assert_eq!(look(&doc), (None, false));
    assert_eq!(para0(&doc).props_of_char(1).italic, None);
}

#[test]
fn a_picture_is_measured_against_its_paragraphs_style() {
    let mut picf = vec![0u8; 0x44];
    let png = b"\x89PNG\r\n\x1a\n\0\0\0\0\0\0\0\0";
    picf[0..4].copy_from_slice(&((0x44 + png.len()) as u32).to_le_bytes());
    picf[4..6].copy_from_slice(&0x44u16.to_le_bytes());
    for at in [28, 30] {
        picf[at..at + 2].copy_from_slice(&1440i16.to_le_bytes());
    }
    for at in [32, 34] {
        picf[at..at + 2].copy_from_slice(&1000u16.to_le_bytes());
    }
    let stds: Vec<Vec<u8>> = styles().iter().map(|s| std_bytes_next(s.0, s.1, 0x0FFF, s.2, &s.3, &s.4)).collect();
    let spec = StructSpec {
        data_stream: [picf.as_slice(), png].concat(),
        chpx_runs: vec![(0, grpprl(&[(0x6A03, &0u32.to_le_bytes()), (C_BOLD, OPPOSITE)]))],
        extra_pairs: vec![(1, stsh_bytes(&stds))],
        papx_entries: vec![(0, 1, Vec::new())],
        ..structured_spec("\u{1}b\r", 3)
    };
    let doc = read(&struct_doc(&spec)).expect("opens");
    let p = para0(&doc);
    assert_eq!((p.objects.len(), p.props.style.as_deref()), (1, Some("Loud")));
    assert_eq!(p.props_at(0).bold, Some(false));
}

/// Each run with a character style has a copy of its id, paid for out of the work budget.
#[test]
fn style_ids_past_the_work_budget_are_left_out() {
    let raw = [super::super::stsh::RawStyle { stk: 2, istd_base: 0x0FFF, name: "Strong".into(), papx: vec![], chpx: vec![] }];
    let styles = super::super::RunStyles { raw: &raw, ..Default::default() };
    let (prls, revs) = (grpprl(&[(C_ISTD, &[0, 0])]), crate::rmark::Revisions::none());
    let work = super::super::Work::new("Strong".len() as u64);
    let read = || super::super::char_props_with_revs(&prls, crate::piece::PrmRef::None, &[], &styles, &work, &revs).style;
    assert_eq!((read(), read()), (Some("Strong".to_string()), None));
}

/// Looking ahead for a paragraph's style stops where the characters a document may have run out,
/// not at a mark that text repeated by the piece table puts far behind them.
#[test]
fn the_look_ahead_for_a_style_ends_with_the_character_budget() {
    let file = aliased_digits_doc(1000, 0);
    let before = super::super::LOOKED_AHEAD.with(|n| n.get());
    assert!(matches!(read(&file), Err(crate::DocbinError::Limit(_))));
    let seen = super::super::LOOKED_AHEAD.with(|n| n.get()) - before;
    assert!(seen > 0 && seen < 10_000, "{seen} of 10,004 characters");
}
