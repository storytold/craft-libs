//! Table cells ([MS-DOC] `sprmPFInTable`, `sprmPFTtp`): what a cell mark ends.

use super::{StructSpec, grpprl, struct_doc, structured_spec, t_def_table};
use crate::read;

#[test]
fn an_empty_last_paragraph_of_a_cell_is_a_line_of_the_cell() {
    // One cell holding "a", a paragraph mark, and then a cell mark with nothing before it; then the row end.
    let text = "a\r\u{7}\u{7}tail\r";
    let ccp = text.chars().count() as u32;
    let in_table = grpprl(&[(0x2416, &[0x01])]);
    let row_end: Vec<u8> = [grpprl(&[(0x2416, &[0x01]), (0x2417, &[0x01])]), t_def_table(&[0, 2880])].concat();
    let spec = StructSpec {
        text,
        papx_entries: vec![(0, 0, in_table.clone()), (2, 0, in_table), (3, 0, row_end), (4, 0, Vec::new())],
        ..structured_spec(text, ccp)
    };
    let doc = read(&struct_doc(&spec)).expect("opens");
    let table = doc.body.iter().find_map(|b| b.as_table()).expect("a table");
    assert_eq!(table.rows.len(), 1);
    assert_eq!(table.rows[0].cells.len(), 1, "the row end is not a cell");
    let lines: Vec<String> = table.rows[0].cells[0].blocks.iter().filter_map(|b| b.as_para()).map(|p| p.text.clone()).collect();
    assert_eq!(lines, ["a", ""]);
}
