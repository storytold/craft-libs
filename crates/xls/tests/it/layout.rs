//! Sheet-wide column and row defaults, each record assembled here from [MS-XLS]; no Excel-produced file is used.

use super::common;

use common::{bof, cat, compound, eof, read_xls, rec};
use craft_xls::Workbook;

fn one_sheet(sheet_records: &[u8]) -> Workbook {
    let xf = rec(0x00E0, &cat(&[&common::u16s(&[0, 0, 0]), &[0; 14]]));
    let globals = |pos: u32| cat(&[&bof(0x0005), &xf, &rec(0x0085, &cat(&[&pos.to_le_bytes(), &[0, 0, 6, 0], b"Sheet1"])), &eof()]);
    let sheet = cat(&[&bof(0x0010), sheet_records, &eof()]);
    let stream = cat(&[&globals(globals(0).len() as u32), &sheet]);
    read_xls(&compound("Workbook", &stream)).unwrap().0
}

fn width_of(records: &[Vec<u8>]) -> Option<u16> {
    one_sheet(&records.concat()).sheets[0].default_col_width
}

#[test]
fn the_default_column_width_comes_from_standard_width_else_def_col_width() {
    let standard = |w: u16| rec(0x0099, &w.to_le_bytes());
    let chars = |n: u16| rec(0x0055, &n.to_le_bytes());
    assert_eq!(width_of(&[]), None, "no record: the sheet states nothing");
    assert_eq!(width_of(&[chars(8)]), None, "Excel's own 8 characters state nothing");
    assert_eq!(width_of(&[standard(6272)]), Some(6272), "1/256 of a character, as ColInfo counts");
    // DefColWidth counts whole characters without padding: more characters give a wider column by exactly that many.
    let (narrow, wide) = (width_of(&[chars(12)]).unwrap(), width_of(&[chars(20)]).unwrap());
    assert!(narrow > 12 * 256 && wide - narrow == 8 * 256, "whole characters plus the same padding: {narrow} {wide}");
    // StandardWidth wins whichever record comes first.
    assert_eq!(width_of(&[chars(20), standard(6272)]), Some(6272));
    assert_eq!(width_of(&[standard(6272), chars(20)]), Some(6272));
}
