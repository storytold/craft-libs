//! A table's direction (`style:writing-mode` on its `style:table-properties`, ODF 1.3
//! §20.404.7) survives saving and reopening.

use craft_wordmodel::{Block, Document, Table};
use std::sync::Arc;

/// Whether the first table of `doc` runs right to left after an ODT round trip.
fn reopened_rtl(rtl: bool) -> bool {
    let mut doc = Document::from_text("");
    let mut t = Table::new(2, 3, 400.0);
    t.props.bidi_visual = rtl;
    doc.body.push(Arc::new(Block::Table(t)));
    let back = craft_odf::text::import(&craft_odf::text::export(&doc).unwrap()).unwrap();
    back.body.iter().find_map(|b| b.as_table()).expect("a table").props.bidi_visual
}

#[test]
fn a_right_to_left_table_stays_right_to_left() {
    assert!(reopened_rtl(true));
}

#[test]
fn a_left_to_right_table_stays_left_to_right() {
    assert!(!reopened_rtl(false));
}
