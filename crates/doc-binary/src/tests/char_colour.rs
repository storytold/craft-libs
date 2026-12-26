//! Text colour as a `COLORREF` ([MS-DOC] `sprmCCv`): its fourth byte says whether it is automatic.

use craft_wordmodel::Rgb;
use craft_wordmodel::props::TextColor;

use super::{RichSpec, grpprl, rich_doc};
use crate::read;

#[test]
fn a_colorref_with_the_automatic_flag_is_the_automatic_colour() {
    let spec = RichSpec {
        text: "ab\r",
        styles: vec![(1, 0x0FFF, "Normal", Vec::new(), Vec::new())],
        fonts: vec!["Times New Roman"],
        // "a": the colour 10, 20, 30 flagged automatic; "b": the same colour, not flagged.
        chpx_runs: vec![(0, grpprl(&[(0x6870, &[10, 20, 30, 0xFF])])), (1, grpprl(&[(0x6870, &[10, 20, 30, 0x00])]))],
        papx_entries: vec![(0, 0, Vec::new())],
    };
    let doc = read(&rich_doc(&spec)).expect("opens");
    let p = doc.body[0].as_para().expect("a paragraph");
    assert_eq!(p.props_of_char(0).color, Some(TextColor::Auto));
    assert_eq!(p.props_of_char(1).color, Some(TextColor::Rgb(Rgb(10, 20, 30))));
}
