//! Where outline summaries sit (WsBool, [MS-XLS] 2.4.351), assembled here from the specification; no Excel-produced file is used.

use super::common;

use common::{bof, cat, compound, eof, read_xls, rec, u16s};

/// The sheet's (summary rows above, summary columns left) for the given WsBool flags, or for no WsBool record.
fn summaries(ws_bool: Option<u16>) -> (bool, bool) {
    let xf = rec(0x00E0, &cat(&[&u16s(&[0, 0, 0]), &[0; 14]]));
    let globals = |pos: u32| cat(&[&bof(0x0005), &xf, &rec(0x0085, &cat(&[&pos.to_le_bytes(), &[0, 0, 6, 0], b"Sheet1"])), &eof()]);
    let record = ws_bool.map(|flags| rec(0x0081, &flags.to_le_bytes())).unwrap_or_default();
    let sheet = cat(&[&bof(0x0010), &record, &eof()]);
    let stream = cat(&[&globals(globals(0).len() as u32), &sheet]);
    let s = &read_xls(&compound("Workbook", &stream)).unwrap().0.sheets[0];
    (s.summary_rows_above, s.summary_cols_left)
}

const ROWS_BELOW: u16 = 0x0040;
const COLS_RIGHT: u16 = 0x0080;

#[test]
fn summaries_sit_below_and_right_unless_the_record_says_otherwise() {
    assert_eq!(summaries(None), (false, false), "Excel's default without the record");
    assert_eq!(summaries(Some(ROWS_BELOW | COLS_RIGHT)), (false, false));
    assert_eq!(summaries(Some(COLS_RIGHT)), (true, false), "rows above");
    assert_eq!(summaries(Some(ROWS_BELOW)), (false, true), "columns left");
    assert_eq!(summaries(Some(0)), (true, true));
}
