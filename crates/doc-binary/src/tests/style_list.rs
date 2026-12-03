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
