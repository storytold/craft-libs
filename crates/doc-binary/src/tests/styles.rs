//! Style ids: a character style and a paragraph style may be named alike.

use craft_wordmodel::styles::StyleKind;

use super::{RichSpec, grpprl, rich_doc};
use crate::read;

#[test]
fn a_character_style_named_like_a_paragraph_style_has_an_id_of_its_own() {
    let bold = grpprl(&[(0x0835, &[1])]);
    let centered = grpprl(&[(0x2461, &[1])]);
    let spec = RichSpec {
        text: "x\r",
        styles: vec![
            (1, 0x0FFF, "Normal", Vec::new(), Vec::new()),
            (2, 0x0FFF, "Sidebar Note", Vec::new(), bold),
            (1, 0, "Sidebar Note", centered, Vec::new()),
        ],
        fonts: vec!["Times New Roman"],
        chpx_runs: vec![(0, Vec::new())],
        papx_entries: vec![(1, 2, Vec::new())],
    };
    let doc = read(&rich_doc(&spec)).expect("opens");
    let ids: Vec<&str> = doc.styles.styles.iter().filter(|s| s.name == "Sidebar Note").map(|s| s.id.as_str()).collect();
    assert_eq!(ids.len(), 2, "the two styles stay apart");
    assert_ne!(ids[0], ids[1], "an id each");
    // The paragraph is in the paragraph style, not in the character style that shares its name.
    let id = doc.body[0].as_para().and_then(|p| p.props.style.clone()).expect("the paragraph names a style");
    assert_eq!(doc.styles.get(&id).map(|s| s.kind), Some(StyleKind::Paragraph));
}

#[test]
fn a_style_literally_named_like_a_suffixed_id_keeps_an_id_of_its_own() {
    let spec = RichSpec {
        text: "x\r",
        styles: vec![
            (1, 0x0FFF, "Name", Vec::new(), Vec::new()),
            (1, 0x0FFF, "Name", Vec::new(), Vec::new()),
            (1, 0x0FFF, "Name (1)", Vec::new(), Vec::new()),
        ],
        fonts: vec!["Times New Roman"],
        chpx_runs: vec![(0, Vec::new())],
        papx_entries: vec![(1, 2, Vec::new())],
    };
    let doc = read(&rich_doc(&spec)).expect("opens");
    let mut ids: Vec<&str> = doc.styles.styles.iter().filter(|s| s.name.starts_with("Name")).map(|s| s.id.as_str()).collect();
    assert_eq!(ids.len(), 3);
    ids.sort_unstable();
    ids.dedup();
    assert_eq!(ids.len(), 3, "an id each");
}
