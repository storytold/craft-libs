//! A paragraph style's list ([MS-DOC] `sprmPIlfo`, `sprmPIlvl` in its paragraph properties): the
//! style carries it, and a style based on it inherits it.

use craft_wordmodel::props::NumRef;

use super::{RichSpec, grpprl, rich_doc};
use crate::read;

#[test]
fn a_style_keeps_its_list_and_a_style_based_on_it_inherits_it() {
    let in_list = grpprl(&[(0x460B, &3i16.to_le_bytes()), (0x260A, &[1])]);
    let spec = RichSpec {
        text: "x\r",
        styles: vec![
            (1, 0x0FFF, "Normal", Vec::new(), Vec::new()),
            (1, 0, "Steps", in_list, Vec::new()),
            (1, 1, "Steps Deeper", grpprl(&[(0x260A, &[2])]), Vec::new()),
        ],
        fonts: vec!["Times New Roman"],
        chpx_runs: vec![(0, Vec::new())],
        papx_entries: vec![(0, 0, Vec::new())],
    };
    let doc = read(&rich_doc(&spec)).expect("opens");
    let numbering = |name: &str| doc.styles.styles.iter().find(|s| s.name == name).and_then(|s| s.para.numbering);
    assert_eq!(numbering("Steps"), Some(NumRef { num: 3, level: 1 }));
    // The same list, at the level the based-on style says.
    assert_eq!(numbering("Steps Deeper"), Some(NumRef { num: 3, level: 2 }));
    assert_eq!(numbering("Normal"), None);
}

#[test]
fn a_style_can_remove_the_list_its_base_style_supplies() {
    let spec = RichSpec {
        text: "x\r",
        styles: vec![
            (1, 0x0FFF, "Normal", Vec::new(), Vec::new()),
            (1, 0, "Steps", grpprl(&[(0x460B, &3i16.to_le_bytes())]), Vec::new()),
            (1, 1, "Plain Steps", grpprl(&[(0x460B, &0i16.to_le_bytes())]), Vec::new()),
        ],
        fonts: vec!["Times New Roman"],
        chpx_runs: vec![(0, Vec::new())],
        papx_entries: vec![(0, 0, Vec::new())],
    };
    let doc = read(&rich_doc(&spec)).expect("opens");
    let numbering = |name: &str| doc.styles.styles.iter().find(|s| s.name == name).and_then(|s| s.para.numbering);
    assert_eq!(numbering("Plain Steps").map(|n| n.num), Some(0), "an explicit no-list, not an inherited list");
}

/// Styles `Steps` (list 3), and `Plain Steps` based on it, with a paragraph in each.
fn steps_spec(papx_of_item: Vec<u8>) -> RichSpec {
    RichSpec {
        text: "a\rb\r",
        styles: vec![(1, 0x0FFF, "Normal", Vec::new(), Vec::new()), (1, 0, "Steps", grpprl(&[(0x460B, &3i16.to_le_bytes())]), Vec::new())],
        fonts: vec!["Times New Roman"],
        chpx_runs: vec![(0, Vec::new())],
        papx_entries: vec![(1, 1, Vec::new()), (3, 1, papx_of_item)],
    }
}

#[test]
fn a_paragraph_can_remove_the_list_its_style_supplies() {
    for none in [0i16, -2047] {
        let doc = read(&rich_doc(&steps_spec(grpprl(&[(0x460B, &none.to_le_bytes())])))).expect("opens");
        let num = |i: usize| doc.body[i].as_para().and_then(|p| p.props.numbering).map(|n| n.num);
        assert_eq!(num(0), None, "a paragraph that says nothing about a list inherits its style's");
        assert_eq!(num(1), Some(0), "sprmPIlfo {none} names no list: an explicit no-list, not an inherited one");
    }
}

#[test]
fn a_style_with_no_list_over_a_numbered_base_stays_unnumbered_after_a_save() {
    use craft_wordmodel::numbering::{AbstractNum, Level, Num};
    use craft_wordmodel::props::ParaProps;
    use craft_wordmodel::section::NumFormat;
    use craft_wordmodel::styles::{Style, StyleKind};
    let mut d = craft_wordmodel::Document::new();
    let numbering = std::sync::Arc::make_mut(&mut d.numbering);
    numbering.abstracts =
        vec![AbstractNum { id: 7, levels: vec![Level { format: NumFormat::Decimal, text: "%1.".into(), ..Level::default() }], ..Default::default() }];
    numbering.nums = vec![Num { id: 3, abstract_id: 7, ..Default::default() }];
    let style = |id: &str, base: &str, num: u32| Style {
        id: id.into(),
        name: id.into(),
        kind: StyleKind::Paragraph,
        based_on: Some(base.into()),
        para: ParaProps { numbering: Some(NumRef { num, level: 0 }), ..Default::default() },
        ..Default::default()
    };
    let styles = &mut std::sync::Arc::make_mut(&mut d.styles).styles;
    styles.push(style("Steps", "Normal", 3));
    styles.push(style("Plain", "Steps", 0));
    d.body = ["Steps", "Plain"]
        .map(|s| craft_wordmodel::para_block(craft_wordmodel::para::Paragraph::with_text("x", Default::default()).styled(s)))
        .to_vec();
    let back = read(&crate::write(&d).expect("write")).expect("read back");
    let numbering = |name: &str| back.styles.styles.iter().find(|s| s.name == name).and_then(|s| s.para.numbering).map(|n| n.num);
    assert!(numbering("Steps").is_some_and(|n| n != 0), "the base keeps its list");
    assert_eq!(numbering("Plain"), Some(0), "the base's list would come back");
}

#[test]
fn a_paragraph_replaces_the_list_level_and_the_list_of_its_style_on_their_own() {
    let mut spec = steps_spec(grpprl(&[(0x260A, &[2])]));
    spec.styles[1].3 = grpprl(&[(0x260A, &[1]), (0x460B, &3i16.to_le_bytes())]);
    let item = |spec: &RichSpec| read(&rich_doc(spec)).expect("opens").body[1].as_para().and_then(|p| p.props.numbering);
    assert_eq!(item(&spec), Some(NumRef { num: 3, level: 2 }), "the style's list at the paragraph's level");
    spec.papx_entries[1].2 = grpprl(&[(0x460B, &4i16.to_le_bytes())]);
    assert_eq!(item(&spec), Some(NumRef { num: 4, level: 1 }), "the paragraph's list at the style's level");
}
