//! Bookmarks ([MS-DOC] `SttbfBkmk`, `Plcfbkf`, `Plcfbkl`): each FBKF's `ibkl` indexes the limit
//! that ends it, so the ends need not come in the order of the starts.

use craft_wordmodel::para::InlineObject;

use super::{StructSpec, plc, struct_doc, structured_spec, sttbf_bkmk};
use crate::read;

#[test]
fn a_bookmark_ends_at_the_limit_its_ibkl_names() {
    let text = "0123456789ABCDE\r";
    let ccp = text.chars().count() as u32;
    // Three bookmarks that overlap, starting at CPs 1, 3 and 6; the limits, sorted, are 7, 9 and 12.
    // The first ends at the third limit, the second at the first and the third at the second.
    let fbkf: Vec<u8> = [2u16, 0, 1].iter().flat_map(|i| [i.to_le_bytes().to_vec(), vec![0, 0]].concat()).collect();
    let spec = StructSpec {
        text,
        extra_pairs: vec![(21, sttbf_bkmk(&["Alpha", "Beta", "Gamma"])), (22, plc(&[1, 3, 6, ccp + 1], &fbkf)), (23, plc(&[7, 9, 12, ccp + 1], &[]))],
        ..structured_spec(text, ccp)
    };
    let doc = read(&struct_doc(&spec)).expect("opens");
    let p = doc.body.first().and_then(|b| b.as_para()).expect("a paragraph");
    let marks: Vec<String> = p
        .objects
        .iter()
        .filter_map(|o| match o {
            InlineObject::BookmarkStart { name } => Some(format!("+{name}")),
            InlineObject::BookmarkEnd { name } => Some(format!("-{name}")),
            _ => None,
        })
        .collect();
    assert_eq!(marks, ["+Alpha", "+Beta", "+Gamma", "-Beta", "-Gamma", "-Alpha"]);
}
