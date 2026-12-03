//! Paragraph toggles ([MS-DOC] `sprmPFKeep`, `sprmPFKeepFollow`, `sprmPFPageBreakBefore`): off is a
//! value of its own, which overrides what the paragraph's style says.

use super::{RichSpec, grpprl, rich_doc};
use crate::read;

#[test]
fn a_paragraph_that_turns_a_toggle_off_says_so() {
    let off = grpprl(&[(0x2405, &[0]), (0x2406, &[0]), (0x2407, &[0])]);
    let on = grpprl(&[(0x2405, &[1]), (0x2406, &[1]), (0x2407, &[1])]);
    let spec = RichSpec {
        text: "a\rb\r",
        styles: vec![(1, 0x0FFF, "Normal", Vec::new(), Vec::new())],
        fonts: vec!["Times New Roman"],
        chpx_runs: vec![(0, Vec::new())],
        papx_entries: vec![(0, 0, off), (2, 0, on)],
    };
    let doc = read(&rich_doc(&spec)).expect("opens");
    let paras: Vec<_> = doc.body.iter().filter_map(|b| b.as_para()).collect();
    let flags = |i: usize| (paras[i].props.keep_lines, paras[i].props.keep_next, paras[i].props.page_break_before);
    assert_eq!(flags(0), (Some(false), Some(false), Some(false)));
    assert_eq!(flags(1), (Some(true), Some(true), Some(true)));
}
